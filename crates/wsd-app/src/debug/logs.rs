//! Live view of the run's log file and the runtime log level.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::PathBuf;

use log::{Level, LevelFilter};

/// Lines kept in memory for the viewer.
pub const MAX_LINES: usize = 5_000;
/// How much of an existing log the viewer reads when it opens.
const INITIAL_BYTES: u64 = 512 * 1024;
/// Upper bound for one poll, so a burst never stalls a frame.
const MAX_READ: u64 = 4 * 1024 * 1024;

/// The level the app logs at outside the debug mode. `main` keeps the
/// logger's filter open to `Trace` for the app's own targets, so moving the
/// global maximum is enough to change verbosity at runtime.
pub const DEFAULT_LEVEL: LevelFilter = LevelFilter::Info;

pub fn set_level(level: LevelFilter) {
    if std::env::var_os("RUST_LOG").is_none() {
        log::set_max_level(level);
    }
}

#[must_use]
pub fn current_level() -> LevelFilter {
    log::max_level()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub level: Option<Level>,
    pub text: String,
}

/// The level of a `[time LEVEL target] message` line.
#[must_use]
pub fn parse_level(line: &str) -> Option<Level> {
    let header = line.strip_prefix('[')?.split(']').next()?;
    header.split_whitespace().nth(1)?.parse().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFilter {
    /// Lines less severe than this are hidden.
    pub level: Level,
    pub text: String,
}

impl Default for LogFilter {
    fn default() -> Self {
        Self {
            level: Level::Trace,
            text: String::new(),
        }
    }
}

impl LogFilter {
    #[must_use]
    pub fn matches(&self, line: &LogLine) -> bool {
        line.level.is_none_or(|level| level <= self.level)
            && (self.text.is_empty()
                || line
                    .text
                    .to_lowercase()
                    .contains(&self.text.trim().to_lowercase()))
    }
}

/// Follows a log file that the logger may truncate or start over.
pub struct LogTail {
    path: PathBuf,
    offset: u64,
    partial: String,
    lines: VecDeque<LogLine>,
    pub error: Option<String>,
}

impl LogTail {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        let mut tail = Self {
            path,
            offset: 0,
            partial: String::new(),
            lines: VecDeque::new(),
            error: None,
        };
        if let Ok(metadata) = std::fs::metadata(&tail.path) {
            tail.offset = metadata.len().saturating_sub(INITIAL_BYTES);
        }
        let skip_first = tail.offset > 0;
        tail.poll();
        if skip_first {
            // The first line read from the middle of the file is cut off.
            tail.lines.pop_front();
        }
        tail
    }

    #[must_use]
    pub fn lines(&self) -> &VecDeque<LogLine> {
        &self.lines
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// Reads what was appended since the last call; `true` when lines arrived.
    pub fn poll(&mut self) -> bool {
        match self.read_new() {
            Ok(changed) => {
                self.error = None;
                changed
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    fn read_new(&mut self) -> std::io::Result<bool> {
        let mut file = File::open(&self.path)?;
        let length = file.metadata()?.len();
        if length < self.offset {
            // The logger started a new file.
            self.offset = 0;
            self.partial.clear();
        }
        if length == self.offset {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::new();
        file.take(MAX_READ).read_to_end(&mut bytes)?;
        self.offset += bytes.len() as u64;
        self.partial.push_str(&String::from_utf8_lossy(&bytes));
        let Some(end) = self.partial.rfind('\n') else {
            return Ok(false);
        };
        let complete = self.partial[..end].to_owned();
        self.partial.drain(..=end);
        let mut level = self.lines.back().and_then(|line| line.level);
        for text in complete.lines() {
            // Continuation lines of a multi-line message keep its level.
            level = parse_level(text).or(level);
            self.lines.push_back(LogLine {
                level,
                text: text.to_owned(),
            });
        }
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn parses_levels_and_filters_lines() {
        assert_eq!(
            parse_level("[2026-01-01T12:00:00Z WARN wireless_stream_deck] slow"),
            Some(Level::Warn)
        );
        assert_eq!(parse_level("  continued"), None);
        assert_eq!(parse_level("[broken"), None);

        let warn = LogLine {
            level: Some(Level::Warn),
            text: "[t WARN app] Network slow".into(),
        };
        let debug = LogLine {
            level: Some(Level::Debug),
            text: "[t DEBUG app] frame".into(),
        };
        let filter = LogFilter {
            level: Level::Info,
            text: String::new(),
        };
        assert!(filter.matches(&warn));
        assert!(!filter.matches(&debug));
        let filter = LogFilter {
            level: Level::Trace,
            text: "network".into(),
        };
        assert!(filter.matches(&warn));
        assert!(!filter.matches(&debug));
    }

    #[test]
    fn follows_appends_partial_lines_and_restarts() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("app.log");
        std::fs::write(
            &path,
            "[t INFO app] first\n[t ERROR app] second\n  detail\n",
        )
        .unwrap();
        let mut tail = LogTail::new(path.clone());
        let levels = tail
            .lines()
            .iter()
            .map(|line| line.level)
            .collect::<Vec<_>>();
        assert_eq!(
            levels,
            [Some(Level::Info), Some(Level::Error), Some(Level::Error)]
        );

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        write!(file, "[t WARN app] par").unwrap();
        assert!(!tail.poll());
        writeln!(file, "tial").unwrap();
        assert!(tail.poll());
        assert_eq!(tail.lines().back().unwrap().text, "[t WARN app] partial");

        std::fs::write(&path, "[t DEBUG app] new run\n").unwrap();
        assert!(tail.poll());
        assert_eq!(tail.lines().back().unwrap().text, "[t DEBUG app] new run");
    }

    #[test]
    fn keeps_a_bounded_window() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("app.log");
        let text = (0..MAX_LINES + 10)
            .map(|index| format!("[t INFO app] {index}\n"))
            .collect::<String>();
        std::fs::write(&path, text).unwrap();
        let tail = LogTail::new(path);
        assert_eq!(tail.lines().len(), MAX_LINES);
        assert!(
            tail.lines()
                .back()
                .unwrap()
                .text
                .ends_with(&(MAX_LINES + 9).to_string())
        );
    }
}
