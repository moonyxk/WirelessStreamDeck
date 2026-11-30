use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
#[cfg(feature = "hardware")]
use wsd_core::KeyAppearance;
use wsd_core::{Config, DeckModel, DeviceLayout, Page, PageId};

use super::theme;

pub struct DeckView {
    layout: DeviceLayout,
    selected: u8,
    cells: Vec<(u8, Rect)>,
}

impl DeckView {
    #[must_use]
    pub fn new(model: DeckModel) -> Self {
        Self {
            layout: DeviceLayout::for_model(model),
            selected: 0,
            cells: Vec::new(),
        }
    }

    #[must_use]
    pub fn selected(&self) -> u8 {
        self.selected
    }

    #[must_use]
    pub fn layout(&self) -> &DeviceLayout {
        &self.layout
    }

    #[must_use]
    pub fn key_at(&self, column: u16, row: u16) -> Option<u8> {
        let point = Position::new(column, row);
        self.cells
            .iter()
            .find_map(|(key, area)| area.contains(point).then_some(*key))
    }

    pub fn select(&mut self, key: u8) -> bool {
        if key >= self.layout.key_count || key == self.selected {
            return false;
        }
        self.selected = key;
        true
    }

    pub fn move_left(&mut self) {
        let row = self.selected / self.layout.columns;
        let column = self.selected % self.layout.columns;
        if column > 0 {
            self.selected -= 1;
        } else {
            self.selected = row * self.layout.columns + self.layout.columns - 1;
        }
        self.selected = self.selected.min(self.layout.key_count - 1);
    }

    pub fn move_right(&mut self) {
        let row = self.selected / self.layout.columns;
        let column = self.selected % self.layout.columns;
        let next = if column + 1 < self.layout.columns {
            self.selected + 1
        } else {
            row * self.layout.columns
        };
        self.selected = next.min(self.layout.key_count - 1);
    }

    pub fn move_up(&mut self) {
        let row = self.selected / self.layout.columns;
        let column = self.selected % self.layout.columns;
        let next_row = if row == 0 {
            self.layout.rows - 1
        } else {
            row - 1
        };
        self.selected = (next_row * self.layout.columns + column).min(self.layout.key_count - 1);
    }

    pub fn move_down(&mut self) {
        let row = self.selected / self.layout.columns;
        let column = self.selected % self.layout.columns;
        let next_row = (row + 1) % self.layout.rows;
        self.selected = (next_row * self.layout.columns + column).min(self.layout.key_count - 1);
    }

    pub fn render(&mut self, frame: &mut Frame<'_>, area: Rect, config: &Config, page: PageId) {
        self.cells.clear();
        let outer = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(format!(
                " {} - {:?} ",
                page_name(config, page),
                self.layout.model
            ))
            .title_style(
                Style::default()
                    .fg(theme::VIOLET)
                    .add_modifier(Modifier::BOLD),
            );
        let inner = outer.inner(area);
        frame.render_widget(outer, area);
        let row_constraints = (0..self.layout.rows)
            .map(|_| Constraint::Ratio(1, u32::from(self.layout.rows)))
            .collect::<Vec<_>>();
        let rows = Layout::vertical(row_constraints).split(inner);
        for row in 0..usize::from(self.layout.rows) {
            let column_constraints = (0..self.layout.columns)
                .map(|_| Constraint::Ratio(1, u32::from(self.layout.columns)))
                .collect::<Vec<_>>();
            let columns = Layout::horizontal(column_constraints).split(rows[row]);
            for column in 0..usize::from(self.layout.columns) {
                let key = row as u8 * self.layout.columns + column as u8;
                if key >= self.layout.key_count {
                    continue;
                }
                let cell = columns[column];
                self.cells.push((key, cell));
                let appearance = page_at(config, page).and_then(|page| page.keys.get(&key));
                let selected = key == self.selected;
                let background =
                    appearance.map_or(theme::SURFACE, |key| color(key.appearance.background));
                let foreground =
                    appearance.map_or(theme::TEXT, |key| color(key.appearance.text_color));
                let border = if selected {
                    theme::PINK
                } else {
                    appearance
                        .filter(|key| key.appearance.outline)
                        .map_or(theme::BORDER, |_| theme::VIOLET)
                };
                let label = appearance
                    .map(|key| key.appearance.title.trim())
                    .filter(|label| !label.is_empty())
                    .unwrap_or("Unassigned");
                let status = appearance
                    .and_then(|key| key.appearance.live_status.as_deref())
                    .unwrap_or_default();
                let lines = vec![
                    Line::from(Span::styled(
                        format!("{:>2}", key + 1),
                        Style::default()
                            .fg(theme::MUTED)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        truncate(label, cell.width.saturating_sub(4) as usize),
                        Style::default().fg(foreground),
                    )),
                    Line::from(Span::styled(
                        truncate(status, cell.width.saturating_sub(4) as usize),
                        Style::default().fg(theme::MUTED),
                    )),
                ];
                let block = Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(border))
                    .style(Style::default().bg(background).fg(foreground));
                frame.render_widget(Paragraph::new(lines).block(block), cell);
            }
        }
    }
}

pub fn page_at(config: &Config, page: PageId) -> Option<&Page> {
    config.active_profile().and_then(|profile| {
        profile
            .page(page)
            .or_else(|| profile.page(profile.home))
            .or_else(|| profile.pages.first())
    })
}

#[cfg(feature = "hardware")]
pub fn appearance_at(config: &Config, page: PageId, key: u8) -> Option<&KeyAppearance> {
    page_at(config, page)
        .and_then(|page| page.keys.get(&key))
        .map(|key| &key.appearance)
}

fn page_name(config: &Config, page: PageId) -> &str {
    page_at(config, page)
        .map(|page| page.name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("No page")
}

fn color(value: wsd_core::Color) -> Color {
    Color::Rgb(value.r, value.g, value.b)
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max || max == 0 {
        return value.to_owned();
    }
    let mut truncated = value
        .chars()
        .take(max.saturating_sub(1))
        .collect::<String>();
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod tests {
    use super::DeckView;
    use wsd_core::DeckModel;

    #[test]
    fn deck_navigation_wraps_by_row_and_column() {
        let mut deck = DeckView::new(DeckModel::Mini);
        deck.move_left();
        assert_eq!(deck.selected(), 2);
        deck.move_up();
        assert_eq!(deck.selected(), 5);
        deck.move_down();
        assert_eq!(deck.selected(), 2);
        deck.move_right();
        assert_eq!(deck.selected(), 0);
    }
}
