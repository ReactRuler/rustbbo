use jiff::Timestamp;
use jiff::tz::TimeZone;
use platform::clock;

const SAVE_EVERY_S: f64 = 5.0;
const TROUBLE: &str = "! ";
const TIME: &str = "%H:%M:%S";
const NAME: &str = "%Y-%m-%d %H.%M.%S";

#[derive(Debug, Default)]
pub struct Journal {
    file: String,
    lines: Vec<String>,
    saved: usize,
    saved_s: f64,
}

fn time(form: &str) -> String {
    let now = Timestamp::from_millisecond(clock::unix_millis()).unwrap_or_default();
    now.to_zoned_datetime(TimeZone::system()).strftime(form).to_string()
}

pub fn trouble(line: &str) -> String {
    format!("{TROUBLE}{line}")
}

pub fn is_trouble(line: &str) -> bool {
    line.split_once("  ").is_some_and(|(_, said)| said.starts_with(TROUBLE))
}

impl Journal {
    pub fn begin(title: &str) -> Self {
        Self { file: format!("{} {title}", time(NAME)), ..Self::default() }
    }

    pub fn add(&mut self, line: &str) {
        log::info!("presets: {line}");
        self.lines.push(format!("{}  {line}", time(TIME)));
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn unsaved(&mut self, now_s: f64, is_over: bool) -> Option<(String, String)> {
        if self.saved == self.lines.len() || !(is_over || now_s - self.saved_s >= SAVE_EVERY_S) {
            return None;
        }
        (self.saved, self.saved_s) = (self.lines.len(), now_s);
        Some((self.file.clone(), self.lines.join("\r\n") + "\r\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_journal_is_saved_now_and_then_and_at_the_end() {
        let mut journal = Journal::begin("maze");
        assert!(journal.unsaved(100.0, true).is_none());
        journal.add("one");
        let (file, text) = journal.unsaved(100.0, false).unwrap();
        assert!(file.ends_with(" maze") && super::super::format::is_file_name(&file), "{file}");
        assert!(text.ends_with("  one\r\n"));
        journal.add(&trouble("two"));
        assert!(journal.unsaved(102.0, false).is_none());
        assert_eq!(journal.unsaved(102.0, true).unwrap().1.lines().count(), 2);
        assert!(journal.unsaved(200.0, true).is_none());
        assert_eq!(journal.lines().iter().map(|line| is_trouble(line)).collect::<Vec<_>>(), [false, true]);
    }
}
