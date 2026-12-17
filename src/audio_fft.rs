use std::collections::{HashMap, VecDeque};
use std::f32::consts::TAU;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, watch};
use zbus::{
    fdo::DBusProxy,
    proxy,
    zvariant::{OwnedValue, Value},
    Connection,
};

pub const FFT_SIZE: usize = 256;
pub const SPECTRUM_BANDS: usize = 20;
pub const WAVEFORM_SAMPLES: usize = 64;
pub const WATERFALL_HISTORY: usize = 32;

/// Live MPRIS2 media player state queried directly over session D-Bus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MprisState {
    pub player_name: String,
    pub bus_name: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub status: String,
    pub position_secs: u64,
    pub length_secs: u64,
    pub player_count: usize,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MprisCommand {
    PlayPause,
    Next,
    Previous,
    SeekBySecs(i64),
    CyclePlayer,
}

/// Latest live FFT spectrum and MPRIS snapshot produced by the audio background actor.
#[derive(Debug, Clone)]
pub struct AudioFftSnapshot {
    pub bands: [f32; SPECTRUM_BANDS],
    pub waveform: [f32; WAVEFORM_SAMPLES],
    pub rms: f32,
    pub peak: f32,
    pub active_signal: bool,
    pub capture_live: bool,
    pub mpris: MprisState,
}

impl Default for AudioFftSnapshot {
    fn default() -> Self {
        Self {
            bands: [0.0; SPECTRUM_BANDS],
            waveform: [0.0; WAVEFORM_SAMPLES],
            rms: 0.0,
            peak: 0.0,
            active_signal: false,
            capture_live: false,
            mpris: MprisState::default(),
        }
    }
}

/// Smoothed spectrum, waveform, VU, and waterfall visualizer state.
#[derive(Debug, Clone)]
pub struct SpectrumState {
    pub bands: [f32; SPECTRUM_BANDS],
    pub peaks: [f32; SPECTRUM_BANDS],
    peak_hold: [f32; SPECTRUM_BANDS],
    pub waveform: [f32; WAVEFORM_SAMPLES],
    pub rms_db: f32,
    pub peak_db: f32,
    pub vu_level: f32,
    pub vu_peak: f32,
    vu_peak_hold: f32,
    pub bass_energy: f32,
    pub mid_energy: f32,
    pub high_energy: f32,
    pub beat_pulse: f32,
    prev_bass: f32,
    pub waterfall: VecDeque<[u8; SPECTRUM_BANDS]>,
    waterfall_accum: f32,
    pub active_signal: bool,
    pub source_label: &'static str,
}

impl Default for SpectrumState {
    fn default() -> Self {
        Self {
            bands: [0.0; SPECTRUM_BANDS],
            peaks: [0.0; SPECTRUM_BANDS],
            peak_hold: [0.0; SPECTRUM_BANDS],
            waveform: [0.0; WAVEFORM_SAMPLES],
            rms_db: -60.0,
            peak_db: -60.0,
            vu_level: 0.0,
            vu_peak: 0.0,
            vu_peak_hold: 0.0,
            bass_energy: 0.0,
            mid_energy: 0.0,
            high_energy: 0.0,
            beat_pulse: 0.0,
            prev_bass: 0.0,
            waterfall: VecDeque::with_capacity(WATERFALL_HISTORY),
            waterfall_accum: 0.0,
            active_signal: false,
            source_label: "IDLE",
        }
    }
}

impl SpectrumState {
    pub fn update_from_target(
        &mut self,
        target: &[f32],
        dt: f32,
        reduced_motion: bool,
        capture_live: bool,
    ) {
        let clamped_dt = dt.clamp(0.0, 0.05);
        let mut any_signal = false;

        for i in 0..SPECTRUM_BANDS {
            let t = target.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            if t > 0.03 {
                any_signal = true;
            }
            if reduced_motion {
                self.bands[i] = t;
                self.peaks[i] = t;
                self.peak_hold[i] = 0.0;
                continue;
            }

            if t > self.bands[i] {
                let atk = (clamped_dt * 28.0).clamp(0.0, 1.0);
                self.bands[i] += (t - self.bands[i]) * atk;
            } else {
                let rel = (clamped_dt * 11.0).clamp(0.0, 1.0);
                self.bands[i] += (t - self.bands[i]) * rel;
            }
            if self.bands[i] < 0.005 {
                self.bands[i] = 0.0;
            }

            if self.bands[i] >= self.peaks[i] {
                self.peaks[i] = self.bands[i];
                self.peak_hold[i] = 0.22;
            } else if self.peak_hold[i] > 0.0 {
                self.peak_hold[i] = (self.peak_hold[i] - clamped_dt).max(0.0);
            } else {
                self.peaks[i] = (self.peaks[i] - clamped_dt * 0.72).max(self.bands[i]);
            }
        }

        self.bass_energy = self.bands[0..4].iter().sum::<f32>() / 4.0;
        self.mid_energy = self.bands[4..12].iter().sum::<f32>() / 8.0;
        self.high_energy =
            self.bands[12..SPECTRUM_BANDS].iter().sum::<f32>() / (SPECTRUM_BANDS - 12) as f32;

        if reduced_motion {
            self.beat_pulse = 0.0;
            self.prev_bass = self.bass_energy;
        } else {
            let flux = (self.bass_energy - self.prev_bass).max(0.0) * 3.4;
            self.prev_bass = self.bass_energy;
            self.beat_pulse = (self.beat_pulse - clamped_dt * 3.8)
                .max(flux)
                .clamp(0.0, 1.0);
        }

        self.waterfall_accum += clamped_dt;
        if reduced_motion || self.waterfall_accum >= 0.045 || self.waterfall.is_empty() {
            if !reduced_motion {
                self.waterfall_accum = 0.0;
            }
            let mut row = [0u8; SPECTRUM_BANDS];
            for (dst, &v) in row.iter_mut().zip(self.bands.iter()) {
                *dst = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            if self.waterfall.len() >= WATERFALL_HISTORY {
                self.waterfall.pop_front();
            }
            self.waterfall.push_back(row);
        }

        self.active_signal = any_signal;
        self.source_label = if !capture_live {
            "IDLE"
        } else if any_signal {
            "LIVE FFT"
        } else {
            "SILENT"
        };
    }

    pub fn update_pcm_telemetry(
        &mut self,
        waveform: &[f32; WAVEFORM_SAMPLES],
        rms: f32,
        peak: f32,
        dt: f32,
        reduced_motion: bool,
        muted: bool,
    ) {
        let clamped_dt = dt.clamp(0.0, 0.05);
        if muted {
            self.waveform = [0.0; WAVEFORM_SAMPLES];
            self.rms_db = -60.0;
            self.peak_db = -60.0;
            self.vu_level = 0.0;
            self.vu_peak = 0.0;
            self.vu_peak_hold = 0.0;
            return;
        }

        for (dst, &src) in self.waveform.iter_mut().zip(waveform.iter()) {
            let s = src.clamp(-1.0, 1.0);
            if reduced_motion {
                *dst = s;
            } else {
                let blend = (clamped_dt * 34.0).clamp(0.0, 1.0);
                *dst += (s - *dst) * blend;
            }
        }

        self.rms_db = (20.0 * rms.max(1e-3).log10()).clamp(-60.0, 0.0);
        self.peak_db = (20.0 * peak.max(1e-3).log10()).clamp(-60.0, 0.0);
        let target_vu = ((self.rms_db + 54.0) / 54.0).clamp(0.0, 1.0);
        let target_pk = ((self.peak_db + 54.0) / 54.0).clamp(target_vu, 1.0);

        if reduced_motion {
            self.vu_level = target_vu;
            self.vu_peak = target_pk;
            self.vu_peak_hold = 0.0;
        } else {
            let atk = if target_vu > self.vu_level {
                (clamped_dt * 26.0).clamp(0.0, 1.0)
            } else {
                (clamped_dt * 9.0).clamp(0.0, 1.0)
            };
            self.vu_level += (target_vu - self.vu_level) * atk;
            let peak_cand = target_pk.max(self.vu_level);
            if peak_cand >= self.vu_peak {
                self.vu_peak = peak_cand;
                self.vu_peak_hold = 0.24;
            } else if self.vu_peak_hold > 0.0 {
                self.vu_peak_hold = (self.vu_peak_hold - clamped_dt).max(0.0);
            } else {
                self.vu_peak = (self.vu_peak - clamped_dt * 0.65).max(self.vu_level);
            }
        }
    }

    pub fn step_demo(
        &mut self,
        phase_secs: f32,
        vol_ratio: f32,
        muted: bool,
        dt: f32,
        reduced_motion: bool,
    ) {
        let mut target = [0.0f32; SPECTRUM_BANDS];
        let mut wf = [0.0f32; WAVEFORM_SAMPLES];
        let mut sum_sq = 0.0f32;
        let mut max_abs = 0.0f32;
        let amp = if muted {
            0.0
        } else {
            vol_ratio.clamp(0.15, 1.15)
        };
        if !muted {
            for (i, slot) in target.iter_mut().enumerate() {
                let u = i as f32 / SPECTRUM_BANDS as f32;
                let bass_env = (1.0 - u * 0.45).max(0.35);
                let beat = (phase_secs * 6.8 - u * 2.2).sin() * 0.5 + 0.5;
                let harm = (phase_secs * 11.4 + i as f32 * 0.95).cos() * 0.5 + 0.5;
                let shimmer = (phase_secs * 17.2 - i as f32 * 1.4).sin() * 0.5 + 0.5;
                let val = (0.14 + 0.48 * beat + 0.24 * harm + 0.14 * shimmer) * bass_env * amp;
                *slot = val.clamp(0.04, 1.0);
            }
            let beat_mod = 0.55 + 0.45 * ((phase_secs * 6.8).sin() * 0.5 + 0.5);
            for (i, dst) in wf.iter_mut().enumerate() {
                let u = i as f32 / WAVEFORM_SAMPLES as f32;
                let fund = (u * TAU * 2.0 + phase_secs * 5.0).sin() * 0.52;
                let fifth = (u * TAU * 3.0 - phase_secs * 8.2).sin() * 0.28;
                let shim = (u * TAU * 7.0 + phase_secs * 14.0).cos() * 0.16;
                let s = ((fund + fifth + shim) * amp * beat_mod).clamp(-1.0, 1.0);
                *dst = s;
                sum_sq += s * s;
                max_abs = max_abs.max(s.abs());
            }
        }
        let rms = (sum_sq / WAVEFORM_SAMPLES as f32).sqrt();
        self.update_from_target(&target, dt, reduced_motion, true);
        self.update_pcm_telemetry(&wf, rms, max_abs, dt, reduced_motion, muted);
        self.source_label = if muted { "MUTED" } else { "DEMO FFT" };
    }
}

/// Extract a zero-crossing-triggered downsampled waveform plus RMS and peak amplitudes.
pub fn extract_triggered_waveform(samples: &[f32]) -> ([f32; WAVEFORM_SAMPLES], f32, f32) {
    let mut out = [0.0f32; WAVEFORM_SAMPLES];
    if samples.is_empty() {
        return (out, 0.0, 0.0);
    }

    let mut sum_sq = 0.0f32;
    let mut peak = 0.0f32;
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        sum_sq += clamped * clamped;
        peak = peak.max(clamped.abs());
    }
    let rms = (sum_sq / samples.len() as f32).sqrt();

    let search_end = (samples.len() / 2).max(1);
    let mut trigger = 0usize;
    for i in 1..search_end {
        if samples[i - 1] <= 0.0 && samples[i] > 0.0 {
            trigger = i;
            break;
        }
    }

    let window = &samples[trigger..];
    if window.len() == 1 {
        out.fill(window[0].clamp(-1.0, 1.0));
        return (out, rms, peak);
    }

    let max_idx = (window.len() - 1) as f32;
    let denom = (WAVEFORM_SAMPLES - 1).max(1) as f32;
    for (i, dst) in out.iter_mut().enumerate() {
        let fidx = (i as f32 / denom) * max_idx;
        let idx0 = fidx.floor() as usize;
        let idx1 = (idx0 + 1).min(window.len() - 1);
        let frac = fidx - idx0 as f32;
        let sample = window[idx0] + (window[idx1] - window[idx0]) * frac;
        *dst = sample.clamp(-1.0, 1.0);
    }

    (out, rms, peak)
}

/// Decode little-endian 16-bit signed PCM bytes into normalized `-1.0..=1.0` floats.
pub fn pcm_s16le_to_f32(bytes: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
        out.push(sample as f32 / 32768.0);
    }
    out
}

/// Pure-Rust Radix-2 Cooley-Tukey FFT mapped to `num_bands` logarithmic perceptual bars (`0.0..=1.0`).
pub fn compute_fft_bands(samples: &[f32], num_bands: usize) -> Vec<f32> {
    if num_bands == 0 {
        return Vec::new();
    }
    let n = FFT_SIZE;
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];

    let start = samples.len().saturating_sub(n);
    let slice = &samples[start..];
    let offset = n.saturating_sub(slice.len());
    for (idx, &s) in slice.iter().enumerate() {
        let pos = offset + idx;
        let hann = 0.5 * (1.0 - (TAU * pos as f32 / (n - 1) as f32).cos());
        re[pos] = s * hann;
    }

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Iterative Cooley-Tukey butterflies
    let mut len = 2usize;
    while len <= n {
        let half = len / 2;
        let angle_step = -TAU / len as f32;
        let w_step_re = angle_step.cos();
        let w_step_im = angle_step.sin();

        let mut base = 0usize;
        while base < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let even = base + k;
                let odd = even + half;
                let t_re = w_re * re[odd] - w_im * im[odd];
                let t_im = w_re * im[odd] + w_im * re[odd];

                re[odd] = re[even] - t_re;
                im[odd] = im[even] - t_im;
                re[even] += t_re;
                im[even] += t_im;

                let next_w_re = w_re * w_step_re - w_im * w_step_im;
                w_im = w_re * w_step_im + w_im * w_step_re;
                w_re = next_w_re;
            }
            base += len;
        }
        len <<= 1;
    }

    let half_bins = n / 2;
    let mut mags = vec![0.0f32; half_bins];
    let scale = 2.0 / n as f32;
    for bin in 1..half_bins {
        mags[bin] = (re[bin] * re[bin] + im[bin] * im[bin]).sqrt() * scale;
    }

    let nb = num_bands as f32;
    let max_bin = (half_bins - 1) as f32;
    let mut bands = Vec::with_capacity(num_bands);
    for b in 0..num_bands {
        let f0 = max_bin.powf(b as f32 / nb);
        let f1 = max_bin.powf((b + 1) as f32 / nb);
        let b0 = (f0.floor() as usize).clamp(1, half_bins - 1);
        let b1 = (f1.ceil() as usize).clamp(b0 + 1, half_bins);

        let mut peak = 0.0f32;
        for &m in &mags[b0..b1] {
            if m > peak {
                peak = m;
            }
        }
        let db = 20.0 * (peak + 1e-6).log10();
        let norm = ((db + 52.0) / 48.0).clamp(0.0, 1.0);
        bands.push(norm);
    }
    bands
}

enum AudioFftIntent {
    SetActive(bool),
    Mpris(MprisCommand),
    Shutdown,
}

/// Non-blocking handle to the PipeWire/PulseAudio live FFT + MPRIS2 D-Bus actor.
pub struct AudioFftHandle {
    intent_tx: mpsc::Sender<AudioFftIntent>,
    rx: watch::Receiver<AudioFftSnapshot>,
}

impl AudioFftHandle {
    pub fn spawn() -> Self {
        let (intent_tx, intent_rx) = mpsc::channel(16);
        let (tx, rx) = watch::channel(AudioFftSnapshot::default());

        tokio::spawn(async move {
            run_audio_fft_actor(intent_rx, tx).await;
        });

        Self { intent_tx, rx }
    }

    pub fn detached() -> Self {
        let (intent_tx, _intent_rx) = mpsc::channel(1);
        let (_tx, rx) = watch::channel(AudioFftSnapshot::default());
        Self { intent_tx, rx }
    }

    pub fn set_active(&self, active: bool) {
        let _ = self.intent_tx.try_send(AudioFftIntent::SetActive(active));
    }

    pub fn send_mpris(&self, cmd: MprisCommand) {
        let _ = self.intent_tx.try_send(AudioFftIntent::Mpris(cmd));
    }

    pub fn try_recv(&mut self) -> Option<AudioFftSnapshot> {
        if self.rx.has_changed().unwrap_or(false) {
            return Some(self.rx.borrow_and_update().clone());
        }
        None
    }

    pub fn shutdown(&self) {
        let _ = self.intent_tx.try_send(AudioFftIntent::Shutdown);
    }
}

#[proxy(
    interface = "org.mpris.MediaPlayer2.Player",
    default_path = "/org/mpris/MediaPlayer2"
)]
trait MprisPlayer {
    #[zbus(property)]
    fn playback_status(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn metadata(&self) -> zbus::Result<HashMap<String, OwnedValue>>;

    #[zbus(property)]
    fn position(&self) -> zbus::Result<i64>;

    fn play_pause(&self) -> zbus::Result<()>;
    fn next(&self) -> zbus::Result<()>;
    fn previous(&self) -> zbus::Result<()>;
    fn seek(&self, offset: i64) -> zbus::Result<()>;
}

async fn run_audio_fft_actor(
    mut intent_rx: mpsc::Receiver<AudioFftIntent>,
    tx: watch::Sender<AudioFftSnapshot>,
) {
    let mut active = false;
    let mut child: Option<Child> = None;
    let mut ring = vec![0.0f32; FFT_SIZE];
    let mut ring_pos = 0usize;
    let mut read_buf = [0u8; 512];
    let mut session_conn: Option<Connection> = None;
    let mut preferred_bus: Option<String> = None;
    let mut current = AudioFftSnapshot::default();
    let mut mpris_tick = tokio::time::interval(Duration::from_secs(1));
    mpris_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        if active && child.is_none() {
            child = spawn_monitor_capture();
            current.capture_live = child.is_some();
            if child.is_some() {
                let _ = tx.send(current.clone());
            }
        } else if !active && child.is_some() {
            if let Some(mut c) = child.take() {
                let _ = c.kill().await;
            }
            current.capture_live = false;
            current.active_signal = false;
            current.bands = [0.0; SPECTRUM_BANDS];
            current.waveform = [0.0; WAVEFORM_SAMPLES];
            current.rms = 0.0;
            current.peak = 0.0;
            let _ = tx.send(current.clone());
        }

        tokio::select! {
            Some(intent) = intent_rx.recv() => {
                match intent {
                    AudioFftIntent::SetActive(en) => {
                        active = en;
                        if active {
                            if session_conn.is_none() {
                                session_conn = Connection::session().await.ok();
                            }
                            if let Some(ref conn) = session_conn {
                                current.mpris = poll_mpris_state(conn, preferred_bus.as_deref()).await;
                                let _ = tx.send(current.clone());
                            }
                        }
                    }
                    AudioFftIntent::Mpris(cmd) => {
                        if session_conn.is_none() {
                            session_conn = Connection::session().await.ok();
                        }
                        if let Some(ref conn) = session_conn {
                            match cmd {
                                MprisCommand::CyclePlayer => {
                                    preferred_bus = next_mpris_bus_name(
                                        conn,
                                        preferred_bus.as_deref().or((!current.mpris.bus_name.is_empty()).then_some(current.mpris.bus_name.as_str())),
                                    )
                                    .await;
                                    current.mpris = poll_mpris_state(conn, preferred_bus.as_deref()).await;
                                    let _ = tx.send(current.clone());
                                }
                                _ => {
                                    if !current.mpris.bus_name.is_empty() {
                                        let _ = send_mpris_command(conn, &current.mpris.bus_name, cmd).await;
                                    }
                                    tokio::time::sleep(Duration::from_millis(80)).await;
                                    current.mpris = poll_mpris_state(conn, preferred_bus.as_deref()).await;
                                    let _ = tx.send(current.clone());
                                }
                            }
                        }
                    }
                    AudioFftIntent::Shutdown => break,
                }
            }

            read_res = async {
                match child.as_mut().and_then(|c| c.stdout.as_mut()) {
                    Some(stdout) => stdout.read(&mut read_buf).await,
                    None => std::future::pending().await,
                }
            } => {
                match read_res {
                    Ok(0) | Err(_) => {
                        if let Some(mut c) = child.take() {
                            let _ = c.kill().await;
                        }
                        current.capture_live = false;
                        current.active_signal = false;
                        current.bands = [0.0; SPECTRUM_BANDS];
                        current.waveform = [0.0; WAVEFORM_SAMPLES];
                        current.rms = 0.0;
                        current.peak = 0.0;
                        let _ = tx.send(current.clone());
                        tokio::time::sleep(Duration::from_millis(800)).await;
                    }
                    Ok(n) => {
                        let samples = pcm_s16le_to_f32(&read_buf[..n]);
                        for s in samples {
                            ring[ring_pos] = s;
                            ring_pos = (ring_pos + 1) % FFT_SIZE;
                        }
                        let mut ordered = [0.0f32; FFT_SIZE];
                        for (i, dst) in ordered.iter_mut().enumerate() {
                            *dst = ring[(ring_pos + i) % FFT_SIZE];
                        }
                        let computed = compute_fft_bands(&ordered, SPECTRUM_BANDS);
                        let (wf, rms, peak) = extract_triggered_waveform(&ordered);
                        let mut any_sig = false;
                        for (i, v) in computed.iter().enumerate() {
                            current.bands[i] = *v;
                            if *v > 0.03 {
                                any_sig = true;
                            }
                        }
                        current.waveform = wf;
                        current.rms = rms;
                        current.peak = peak;
                        current.active_signal = any_sig;
                        current.capture_live = true;
                        let _ = tx.send(current.clone());
                    }
                }
            }

            _ = mpris_tick.tick(), if active => {
                if session_conn.is_none() {
                    session_conn = Connection::session().await.ok();
                }
                if let Some(ref conn) = session_conn {
                    current.mpris = poll_mpris_state(conn, preferred_bus.as_deref()).await;
                    let _ = tx.send(current.clone());
                }
            }
        }
    }

    if let Some(mut c) = child.take() {
        let _ = c.kill().await;
    }
}

fn spawn_monitor_capture() -> Option<Child> {
    if let Ok(c) = Command::new("parec")
        .args([
            "--format=s16le",
            "--rate=16000",
            "--channels=1",
            "--latency-msec=25",
            "--device=@DEFAULT_MONITOR@",
            "--client-name=hachi",
            "--stream-name=spectrum",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    {
        return Some(c);
    }

    Command::new("pw-cat")
        .args([
            "--record",
            "-P",
            "stream.capture.sink=true",
            "--format=s16",
            "--rate=16000",
            "--channels=1",
            "--raw",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()
}

async fn list_mpris_candidates(conn: &Connection) -> Vec<String> {
    let Ok(dbus) = DBusProxy::new(conn).await else {
        return Vec::new();
    };
    let Ok(names) = dbus.list_names().await else {
        return Vec::new();
    };
    let mut candidates: Vec<String> = names
        .into_iter()
        .map(|n| n.as_str().to_string())
        .filter(|n| n.starts_with("org.mpris.MediaPlayer2."))
        .collect();
    candidates.sort();
    candidates
}

async fn next_mpris_bus_name(conn: &Connection, current_bus: Option<&str>) -> Option<String> {
    let candidates = list_mpris_candidates(conn).await;
    if candidates.is_empty() {
        return None;
    }
    if let Some(cur) = current_bus {
        if let Some(idx) = candidates.iter().position(|c| c == cur) {
            return Some(candidates[(idx + 1) % candidates.len()].clone());
        }
    }
    Some(candidates[0].clone())
}

async fn poll_mpris_state(conn: &Connection, preferred_bus: Option<&str>) -> MprisState {
    let mut candidates = list_mpris_candidates(conn).await;
    let player_count = candidates.len();
    if let Some(pref) = preferred_bus {
        if let Some(idx) = candidates.iter().position(|c| c == pref) {
            let chosen = candidates.remove(idx);
            candidates.insert(0, chosen);
        }
    }

    let mut best: Option<MprisState> = None;
    for (idx, bus_name) in candidates.into_iter().enumerate() {
        let Ok(builder) = MprisPlayerProxy::builder(conn).destination(bus_name.clone()) else {
            continue;
        };
        let Ok(proxy) = builder.build().await else {
            continue;
        };
        let status = proxy
            .playback_status()
            .await
            .unwrap_or_else(|_| "Stopped".into());
        let meta = proxy.metadata().await.unwrap_or_default();
        let pos_us = proxy.position().await.unwrap_or(0).max(0) as u64;

        let title = meta
            .get("xesam:title")
            .and_then(|v| value_as_string(v))
            .unwrap_or_default();
        let artist = meta
            .get("xesam:artist")
            .and_then(|v| value_as_artist(v))
            .unwrap_or_default();
        let album = meta
            .get("xesam:album")
            .and_then(|v| value_as_string(v))
            .unwrap_or_default();
        let len_us = meta
            .get("mpris:length")
            .and_then(|v| value_as_u64(v))
            .unwrap_or(0);
        let player_name = bus_name
            .trim_start_matches("org.mpris.MediaPlayer2.")
            .split('.')
            .next()
            .unwrap_or("player")
            .to_string();

        let state = MprisState {
            player_name,
            bus_name,
            title,
            artist,
            album,
            status: status.clone(),
            position_secs: pos_us / 1_000_000,
            length_secs: len_us / 1_000_000,
            player_count,
            active: true,
        };

        if preferred_bus.is_some() && idx == 0 {
            return state;
        }
        if status.eq_ignore_ascii_case("Playing") {
            return state;
        }
        if best.is_none()
            || (!state.title.is_empty() && best.as_ref().is_some_and(|b| b.title.is_empty()))
        {
            best = Some(state);
        }
    }

    best.unwrap_or_default()
}

async fn send_mpris_command(
    conn: &Connection,
    bus_name: &str,
    cmd: MprisCommand,
) -> Result<(), ()> {
    let builder = MprisPlayerProxy::builder(conn)
        .destination(bus_name.to_string())
        .map_err(|_| ())?;
    let proxy = builder.build().await.map_err(|_| ())?;
    match cmd {
        MprisCommand::PlayPause => proxy.play_pause().await.map_err(|_| ()),
        MprisCommand::Next => proxy.next().await.map_err(|_| ()),
        MprisCommand::Previous => proxy.previous().await.map_err(|_| ()),
        MprisCommand::SeekBySecs(secs) => proxy
            .seek(secs.saturating_mul(1_000_000))
            .await
            .map_err(|_| ()),
        MprisCommand::CyclePlayer => Ok(()),
    }
}

fn value_as_string(v: &Value<'_>) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.as_str().to_string()),
        Value::Value(inner) => value_as_string(inner),
        _ => None,
    }
}

fn value_as_artist(v: &Value<'_>) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.as_str().to_string()),
        Value::Array(arr) => {
            let names: Vec<String> = arr.iter().filter_map(value_as_string).collect();
            if names.is_empty() {
                None
            } else {
                Some(names.join(", "))
            }
        }
        Value::Value(inner) => value_as_artist(inner),
        _ => None,
    }
}

fn value_as_u64(v: &Value<'_>) -> Option<u64> {
    match v {
        Value::U64(n) => Some(*n),
        Value::I64(n) => (*n >= 0).then_some(*n as u64),
        Value::U32(n) => Some(*n as u64),
        Value::I32(n) => (*n >= 0).then_some(*n as u64),
        Value::Value(inner) => value_as_u64(inner),
        _ => None,
    }
}
