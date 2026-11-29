//! Terminal mouse-event probe using RTT's own `LiveTerminal` and mouse capture (`annot-plan` 5).
//!
//! Move, click, or scroll inside the terminal to inspect raw `crossterm` mouse event kinds
//! (in particular whether buttonless `Moved` events are delivered). Press `q` to quit.

use std::io;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use rtt_tui::{is_stdout_terminal, LiveTerminal};

fn main() -> io::Result<()> {
    if !is_stdout_terminal() {
        eprintln!("mouse-probe requires an interactive terminal (TTY).");
        std::process::exit(1);
    }

    let mut live = LiveTerminal::enter()?;
    live.set_mouse_capture(true)?;

    let mut total_events: u64 = 0;
    let mut moved_events: u64 = 0;
    let mut last_line = String::from("Waiting for mouse events... (move mouse, click, or scroll)");

    let res = run_probe(
        &mut live,
        &mut total_events,
        &mut moved_events,
        &mut last_line,
    );
    let restore_res = live.restore();
    res.and(restore_res)
}

fn run_probe(
    live: &mut LiveTerminal,
    total_events: &mut u64,
    moved_events: &mut u64,
    last_line: &mut String,
) -> io::Result<()> {
    let mut dirty = true;
    loop {
        if dirty {
            draw_probe(live, *total_events, *moved_events, last_line)?;
            dirty = false;
        }

        if !event::poll(Duration::from_millis(100))? {
            continue;
        }

        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                let is_quit = matches!(key.code, KeyCode::Char('q' | 'Q') | KeyCode::Esc)
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL));
                if is_quit {
                    return Ok(());
                }
            }
            Event::Mouse(ev) => {
                *total_events += 1;
                if matches!(ev.kind, MouseEventKind::Moved) {
                    *moved_events += 1;
                }
                *last_line = format!(
                    "kind={:?}  x={} y={}  mods={:?}  (total={}, moved={})",
                    ev.kind, ev.column, ev.row, ev.modifiers, *total_events, *moved_events
                );
                dirty = true;
            }
            Event::Resize(_, _) => {
                dirty = true;
            }
            _ => {}
        }
    }
}

fn draw_probe(
    live: &mut LiveTerminal,
    total_events: u64,
    moved_events: u64,
    last_line: &str,
) -> io::Result<()> {
    live.terminal_mut().draw(|frame| {
        let area: Rect = frame.area();
        if area.width == 0 || area.height == 0 {
            return;
        }
        let buf = frame.buffer_mut();
        let w = usize::from(area.width);
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let dim = Style::default().add_modifier(Modifier::DIM);

        buf.set_stringn(
            area.x,
            area.y,
            "RTT mouse-probe (LiveTerminal + EnableMouseCapture) — press q to quit",
            w,
            bold,
        );
        if area.height >= 3 {
            buf.set_stringn(area.x, area.y + 2, last_line, w, Style::default());
        }
        if area.height >= 5 {
            let status = if moved_events > 0 {
                format!("Moved events received: YES ({moved_events} / {total_events})")
            } else {
                format!("Moved events received: NO yet (total mouse events: {total_events})")
            };
            buf.set_stringn(area.x, area.y + 4, status, w, dim);
        }
    })?;
    Ok(())
}
