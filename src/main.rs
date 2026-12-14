#![allow(dead_code)]
mod app;
mod audio_fft;
mod cli;
mod cli_tools;
mod config;
mod daemon;
mod demo;
mod diagnostics;
mod error;
mod fonts;
mod processes;
mod telemetry;
mod toolbox;
mod ui;

#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::panic;
use std::time::Instant;

use anyhow::Result;
use crossterm::{
    event::{
        DisableMouseCapture, EnableMouseCapture, Event, EventStream, KeyEventKind, MouseEventKind,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use futures::StreamExt;
use ratatui::{backend::CrosstermBackend, Terminal};

use crate::app::App;
use crate::audio_fft::AudioFftHandle;
use crate::cli::CliAction;
use crate::cli_tools::CliToolsHandle;
use crate::config::load_config;
use crate::daemon::DaemonHandle;
use crate::fonts::FontsHandle;
use crate::processes::ProcessHandle;
use crate::telemetry::TelemetryHandle;
use crate::toolbox::ToolboxHandle;

fn restore_terminal_raw() {
    let _ = disable_raw_mode();
    let mut stdout = io::stdout();
    let _ = stdout.write_all(b"\x1b[?2026l");
    let _ = stdout.flush();
    let _ = execute!(stdout, LeaveAlternateScreen, DisableMouseCapture);
}

#[tokio::main]
async fn main() -> Result<()> {
    let action = match cli::parse_env() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {}\nRun 'hachi --help' for usage.", e);
            std::process::exit(2);
        }
    };

    let overrides = match action {
        CliAction::RunTui(ov) => ov,
        other => {
            let code = cli::execute_headless(other).await;
            if code != 0 {
                std::process::exit(code);
            }
            return Ok(());
        }
    };

    // Install panic hook so terminal is always cleanly restored on unexpected crash
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        restore_terminal_raw();
        default_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.hide_cursor()?;

    let mut app = if overrides.demo {
        let cfg = load_config();
        App::new_demo(cfg, overrides)
    } else {
        // Spawn background actors (D-Bus, Sysfs Telemetry, Async CLI Tools)
        let daemon = DaemonHandle::spawn();
        daemon.refresh();
        let telemetry = TelemetryHandle::spawn();
        let cli_tools = CliToolsHandle::spawn();
        let processes = ProcessHandle::spawn();
        let toolbox = ToolboxHandle::spawn();
        let fonts = FontsHandle::spawn();
        let audio_fft = AudioFftHandle::spawn();

        App::new_with_overrides(
            daemon, telemetry, cli_tools, processes, toolbox, fonts, audio_fft, overrides,
        )
    };

    let size = terminal.size()?;
    app.init_ambient(size.width, size.height);

    let result = run_app(&mut terminal, &mut app).await;

    app.shutdown();

    let _ = terminal.backend_mut().write_all(b"\x1b[?2026l");
    for osc in app.take_pending_osc() {
        let _ = terminal.backend_mut().write_all(osc.as_bytes());
    }
    let _ = terminal.backend_mut().flush();
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    result
}

fn draw_frame(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    last_tick: &mut Instant,
) -> Result<()> {
    let frame_start = Instant::now();
    let delta = frame_start.duration_since(*last_tick);
    *last_tick = frame_start;

    app.process_updates();
    app.tick(delta);

    let _ = terminal.backend_mut().write_all(b"\x1b[?2026h");
    let draw_err = terminal
        .draw(|frame| {
            app.render_with_delta(frame, delta);
        })
        .err();
    let _ = terminal.backend_mut().write_all(b"\x1b[?2026l");
    for osc in app.take_pending_osc() {
        let _ = terminal.backend_mut().write_all(osc.as_bytes());
    }
    let _ = terminal.backend_mut().flush();
    if let Some(err) = draw_err {
        return Err(err.into());
    }

    app.record_frame_time(frame_start.elapsed());
    Ok(())
}

async fn run_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<()> {
    let mut reader = EventStream::new();
    let mut last_tick = Instant::now();
    let mut needs_redraw = true;

    loop {
        if needs_redraw {
            draw_frame(terminal, app, &mut last_tick)?;
            needs_redraw = false;
            if app.should_quit {
                break;
            }
        }

        let wait_dur = app.target_frame_interval();
        let sleep = tokio::time::sleep(wait_dur);
        tokio::pin!(sleep);

        tokio::select! {
            _ = &mut sleep => {
                let (mode, _) = app.pacing_mode();
                if mode == "IDLE" {
                    if app.process_updates() {
                        needs_redraw = true;
                    }
                } else {
                    needs_redraw = true;
                }
            }
            maybe_event = reader.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                        app.handle_key(key);
                        if app.should_quit {
                            break;
                        }
                        needs_redraw = true;
                    }
                    Some(Ok(Event::Mouse(mouse))) => {
                        let is_move = matches!(mouse.kind, MouseEventKind::Moved);
                        app.handle_mouse(mouse);
                        if app.should_quit {
                            break;
                        }
                        if !is_move {
                            needs_redraw = true;
                        }
                    }
                    Some(Ok(Event::Resize(width, height))) => {
                        app.resize(width, height);
                        needs_redraw = true;
                    }
                    Some(Err(_)) | None => break,
                    _ => {}
                }
            }
        }
    }

    Ok(())
}
