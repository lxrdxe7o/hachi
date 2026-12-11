#![allow(dead_code)]
mod app;
mod cli_tools;
mod config;
mod daemon;
mod error;
mod fonts;
mod processes;
mod telemetry;
mod toolbox;
mod ui;

#[cfg(test)]
mod tests;

use std::io;
use std::panic;
use std::time::{Duration, Instant};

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
use tokio::time::{interval, MissedTickBehavior};

use crate::app::App;
use crate::cli_tools::CliToolsHandle;
use crate::daemon::DaemonHandle;
use crate::fonts::FontsHandle;
use crate::processes::ProcessHandle;
use crate::telemetry::TelemetryHandle;
use crate::toolbox::ToolboxHandle;

/// Target 60 FPS frame interval (~16.67ms)
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

fn restore_terminal_raw() {
    let _ = disable_raw_mode();
    let mut stdout = io::stdout();
    let _ = execute!(stdout, LeaveAlternateScreen, DisableMouseCapture);
}

#[tokio::main]
async fn main() -> Result<()> {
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

    // Spawn background actors (D-Bus, Sysfs Telemetry, Async CLI Tools)
    let daemon = DaemonHandle::spawn();
    daemon.refresh();
    let telemetry = TelemetryHandle::spawn();
    let cli_tools = CliToolsHandle::spawn();
    let processes = ProcessHandle::spawn();
    let toolbox = ToolboxHandle::spawn();
    let fonts = FontsHandle::spawn();

    let mut app = App::new(daemon, telemetry, cli_tools, processes, toolbox, fonts);

    let size = terminal.size()?;
    app.init_ambient(size.width, size.height);

    let result = run_app(&mut terminal, &mut app).await;

    app.shutdown();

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
    let now = Instant::now();
    let delta = now.duration_since(*last_tick);
    *last_tick = now;

    app.process_updates();
    app.tick(delta);

    terminal.draw(|frame| {
        app.render_with_delta(frame, delta);
    })?;
    Ok(())
}

async fn run_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<()> {
    let mut reader = EventStream::new();
    let mut frame_timer = interval(FRAME_INTERVAL);
    frame_timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_tick = Instant::now();

    loop {
        tokio::select! {
            _ = frame_timer.tick() => {
                draw_frame(terminal, app, &mut last_tick)?;
                if app.should_quit {
                    break;
                }
            }
            maybe_event = reader.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                        app.handle_key(key);
                        if app.should_quit {
                            break;
                        }
                        draw_frame(terminal, app, &mut last_tick)?;
                    }
                    Some(Ok(Event::Mouse(mouse))) => {
                        let is_move = matches!(mouse.kind, MouseEventKind::Moved);
                        app.handle_mouse(mouse);
                        if app.should_quit {
                            break;
                        }
                        if !is_move {
                            draw_frame(terminal, app, &mut last_tick)?;
                        }
                    }
                    Some(Ok(Event::Resize(width, height))) => {
                        app.resize(width, height);
                        draw_frame(terminal, app, &mut last_tick)?;
                    }
                    Some(Err(_)) | None => break,
                    _ => {}
                }
            }
        }
    }

    Ok(())
}
