use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};

use super::theme;

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const MAX_LOG_BYTES: u64 = 64 * 1024;

pub struct LogView {
    path: PathBuf,
    lines: Vec<String>,
    visible: bool,
    next_refresh: Instant,
}

impl LogView {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lines: Vec::new(),
            visible: false,
            next_refresh: Instant::now(),
        }
    }

    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        if self.visible {
            self.next_refresh = Instant::now();
        }
    }

    #[must_use]
    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn poll(&mut self) {
        if !self.visible || Instant::now() < self.next_refresh {
            return;
        }
        match tail_lines(&self.path) {
            Ok(lines) => self.lines = lines,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => self.lines.clear(),
            Err(error) => log::warn!("could not read TUI log: {error}"),
        }
        self.next_refresh = Instant::now() + REFRESH_INTERVAL;
    }

    pub fn render(&self, frame: &mut Frame<'_>, area: Rect) {
        let capacity = area.height.saturating_sub(2) as usize;
        let start = self.lines.len().saturating_sub(capacity);
        let lines = self
            .lines
            .iter()
            .skip(start)
            .map(|line| Line::from(line.as_str()))
            .collect::<Vec<_>>();
        let content = if lines.is_empty() {
            vec![Line::from("No local log entries yet.")]
        } else {
            lines
        };
        frame.render_widget(
            Paragraph::new(content)
                .block(theme::root_block(" Local log - l to return "))
                .wrap(Wrap { trim: false }),
            area,
        );
    }
}

fn tail_lines(path: &std::path::Path) -> std::io::Result<Vec<String>> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let offset = length.saturating_sub(MAX_LOG_BYTES);
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::with_capacity((length - offset).min(MAX_LOG_BYTES) as usize);
    file.read_to_end(&mut bytes)?;
    let contents = String::from_utf8_lossy(&bytes);
    let mut lines = contents.lines().map(str::to_owned).collect::<Vec<_>>();
    if offset > 0 {
        lines.drain(..lines.len().min(1));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::tail_lines;

    #[test]
    fn log_tail_drops_partial_first_line() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "first\nsecond\nthird").unwrap();
        let lines = tail_lines(file.path()).unwrap();
        assert_eq!(lines, ["first", "second", "third"]);
    }
}
