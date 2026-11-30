mod client;
mod deck;
#[cfg(feature = "hardware")]
mod hardware;
mod log;
mod pairing;
mod theme;

use std::io::{self, Stdout};
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::{Frame, Terminal};
use wsd_net::ActionResultStatus;

use crate::settings::{AppPaths, AppSettings};

use self::client::Client;
use self::deck::DeckView;
#[cfg(feature = "hardware")]
use self::hardware::Hardware;
use self::log::LogView;

const TICK_INTERVAL: Duration = Duration::from_millis(50);

pub struct TuiOptions {
    pub pair_code: Option<String>,
}

pub fn run(
    paths: &AppPaths,
    settings: AppSettings,
    options: TuiOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut client = Client::new(paths, settings, options.pair_code).map_err(io::Error::other)?;
    let mut deck = DeckView::new(client.model());
    #[cfg(feature = "hardware")]
    let mut hardware = Hardware::new();
    let mut log = LogView::new(paths.log_file());
    let mut terminal = TuiTerminal::new()?;
    let mut ticks = 0_u64;
    loop {
        client.poll();
        log.poll();
        #[cfg(feature = "hardware")]
        if let Some(hardware) = hardware.as_mut()
            && let Err(error) = hardware.poll(&mut client)
        {
            ::log::warn!("could not update physical Stream Decks: {error}");
        }

        terminal.draw(&mut client, &mut deck, &log, ticks)?;
        ticks = ticks.wrapping_add(1);
        if !crossterm::event::poll(TICK_INTERVAL)? {
            continue;
        }
        match crossterm::event::read()? {
            Event::Key(event)
                if event.kind == KeyEventKind::Press || event.kind == KeyEventKind::Repeat =>
            {
                if event.code == KeyCode::Char('c')
                    && event.modifiers.contains(KeyModifiers::CONTROL)
                {
                    break;
                }
                if event.code == KeyCode::Char('q') && !client.is_pairing() {
                    break;
                }
                if event.code == KeyCode::Esc {
                    break;
                }
                if client.is_pairing() {
                    match event.code {
                        KeyCode::Char(character) => {
                            client.pairing.push(character);
                        }
                        KeyCode::Backspace => client.pairing.pop(),
                        KeyCode::Enter => client.submit_pairing(),
                        _ => {}
                    }
                } else {
                    match event.code {
                        KeyCode::Char('l') => log.toggle(),
                        KeyCode::Left => deck.move_left(),
                        KeyCode::Right => deck.move_right(),
                        KeyCode::Up => deck.move_up(),
                        KeyCode::Down => deck.move_down(),
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            client.press("tui", deck.selected());
                        }
                        KeyCode::Char(character @ '0'..='9') => {
                            let key = if character == '0' {
                                9
                            } else {
                                character as u8 - b'1'
                            };
                            if key < deck.layout().key_count {
                                deck.select(key);
                                client.press("tui", key);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::Mouse(event)
                if matches!(event.kind, MouseEventKind::Down(MouseButton::Left))
                    && !log.visible() =>
            {
                if !client.is_pairing()
                    && let Some(key) = deck.key_at(event.column, event.row)
                {
                    deck.select(key);
                    client.press("tui", key);
                }
            }
            Event::Resize(_, _) => {}
            _ => {}
        }
    }
    Ok(())
}

struct TuiTerminal {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TuiTerminal {
    fn new() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(error) = execute!(
            stdout,
            EnterAlternateScreen,
            crossterm::event::EnableMouseCapture
        ) {
            let _ = disable_raw_mode();
            return Err(error);
        }
        let terminal = Terminal::new(CrosstermBackend::new(stdout)).inspect_err(|_| {
            let _ = execute!(
                io::stdout(),
                LeaveAlternateScreen,
                crossterm::event::DisableMouseCapture,
                crossterm::cursor::Show
            );
            let _ = disable_raw_mode();
        })?;
        Ok(Self { terminal })
    }

    fn draw(
        &mut self,
        client: &mut Client,
        deck: &mut DeckView,
        log: &LogView,
        ticks: u64,
    ) -> io::Result<()> {
        self.terminal
            .draw(|frame| render(frame, client, deck, log, ticks))?;
        Ok(())
    }
}

impl Drop for TuiTerminal {
    fn drop(&mut self) {
        let _ = execute!(
            self.terminal.backend_mut(),
            LeaveAlternateScreen,
            crossterm::event::DisableMouseCapture,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
    }
}

fn render(frame: &mut Frame<'_>, client: &Client, deck: &mut DeckView, log: &LogView, ticks: u64) {
    let chunks = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(8),
        Constraint::Length(4),
    ])
    .split(frame.area());
    let title = format!(
        " Wireless Stream Deck - Client v{} ",
        env!("CARGO_PKG_VERSION")
    );
    let host = client.room_label().unwrap_or_else(|| client.host_label());
    let spinner = ["|", "/", "-", "\\"][(ticks / 4 % 4) as usize];
    let status_prefix =
        if client.is_pairing() || client.status.to_ascii_lowercase().contains("connect") {
            format!("{spinner} ")
        } else {
            String::new()
        };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                title,
                Style::default()
                    .fg(theme::PINK)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" | {} | ", host), Style::default().fg(theme::MUTED)),
            Span::styled(
                format!("{status_prefix}{}", client.status),
                theme::status_style(&client.status),
            ),
        ]))
        .block(theme::root_block(" TUI ")),
        chunks[0],
    );
    if client.is_pairing() {
        render_pairing(frame, chunks[1], client);
    } else if log.visible() {
        log.render(frame, chunks[1]);
    } else {
        deck.render(frame, chunks[1], &client.config, client.active_page);
    }
    render_footer(frame, chunks[2], client, log.visible());
}

fn render_pairing(frame: &mut Frame<'_>, area: ratatui::layout::Rect, client: &Client) {
    let slot_rows = (0..6)
        .map(|index| {
            client
                .pairing
                .code()
                .chars()
                .nth(index)
                .map_or_else(|| "_".to_owned(), |digit| digit.to_string())
        })
        .collect::<Vec<_>>()
        .join("  ");
    let prompt = if client.join_started() {
        "Waiting for the host to accept..."
    } else if client.pairing.ready() {
        "Press Enter to pair"
    } else {
        "Type the six-digit code shown by the host"
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from("Pair with a Desktop Host")
                .alignment(Alignment::Center)
                .style(
                    Style::default()
                        .fg(theme::PINK)
                        .add_modifier(Modifier::BOLD),
                ),
            Line::from(""),
            Line::from(Span::styled(
                slot_rows,
                Style::default()
                    .fg(theme::VIOLET)
                    .add_modifier(Modifier::BOLD),
            ))
            .alignment(Alignment::Center),
            Line::from(""),
            Line::from(Span::styled(prompt, Style::default().fg(theme::MUTED)))
                .alignment(Alignment::Center),
        ])
        .alignment(Alignment::Center)
        .block(theme::root_block(" Pairing "))
        .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_footer(
    frame: &mut Frame<'_>,
    area: ratatui::layout::Rect,
    client: &Client,
    log_visible: bool,
) {
    let line = if let Some(feedback) = client.feedback.as_ref() {
        let (mark, color) = match feedback.status {
            ActionResultStatus::Ok => ("\u{2713}", theme::GREEN),
            ActionResultStatus::Error => ("\u{2717}", theme::RED),
            ActionResultStatus::PermissionRequired => ("!", theme::AMBER),
        };
        Line::from(vec![
            Span::styled(
                format!("{mark} "),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(&feedback.message, Style::default().fg(color)),
        ])
    } else if client.is_pairing() {
        Line::from("Digits enter the code - Backspace deletes - Enter submits - Esc quits")
    } else if log_visible {
        Line::from("l returns to the deck - Esc/q quits")
    } else {
        Line::from("Arrows select - Enter/Space presses - 1-9/0 quick-press - Mouse works - l logs - q quits")
    }
    .style(theme::surface_style());
    frame.render_widget(
        Paragraph::new(line)
            .block(theme::root_block(" Help / Result "))
            .wrap(Wrap { trim: true }),
        area,
    );
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use wsd_core::Config;

    use super::deck::DeckView;

    #[test]
    fn deck_grid_renders_in_a_terminal() {
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        let mut deck = DeckView::new(wsd_core::DeckModel::Mini);
        terminal
            .draw(|frame| {
                deck.render(
                    frame,
                    frame.area(),
                    &Config::default(),
                    wsd_core::PageId::nil(),
                )
            })
            .unwrap();
        let output = terminal.backend().buffer().clone();
        assert!(
            output
                .content()
                .iter()
                .any(|cell| cell.symbol().contains('1'))
        );
        assert!(
            output
                .content()
                .iter()
                .any(|cell| cell.symbol().contains('U'))
        );
    }
}
