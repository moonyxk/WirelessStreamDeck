use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, BorderType};

pub const CANVAS: Color = Color::Rgb(0x0B, 0x10, 0x1A);
pub const SURFACE: Color = Color::Rgb(0x13, 0x19, 0x2A);
pub const BORDER: Color = Color::Rgb(0x4C, 0x3E, 0x6D);
pub const TEXT: Color = Color::Rgb(0xF5, 0xF3, 0xFF);
pub const MUTED: Color = Color::Rgb(0xB2, 0xA9, 0xC7);
pub const PINK: Color = Color::Rgb(0xFF, 0x6F, 0xC8);
pub const VIOLET: Color = Color::Rgb(0xA7, 0x8B, 0xFA);
pub const GREEN: Color = Color::Rgb(0x51, 0xD9, 0xA7);
pub const AMBER: Color = Color::Rgb(0xF4, 0xC4, 0x6B);
pub const RED: Color = Color::Rgb(0xFF, 0x74, 0x83);

pub fn root_block(title: impl Into<String>) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .title(title.into())
        .title_style(Style::default().fg(PINK).add_modifier(Modifier::BOLD))
        .style(Style::default().bg(CANVAS).fg(TEXT))
}

pub fn surface_style() -> Style {
    Style::default().bg(SURFACE).fg(TEXT)
}

pub fn status_style(status: &str) -> Style {
    let status = status.to_ascii_lowercase();
    let color = if status.contains("error")
        || status.contains("failed")
        || status.contains("rejected")
        || status.contains("removed")
        || status.contains("offline")
    {
        RED
    } else if status.contains("pair")
        || status.contains("connect")
        || status.contains("wait")
        || status.contains("reconnect")
    {
        AMBER
    } else if status.contains("online") || status.contains("paired") || status.contains("revision")
    {
        GREEN
    } else {
        VIOLET
    };
    Style::default().fg(color)
}
