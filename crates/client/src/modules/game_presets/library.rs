use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

use crossbeam_channel::{Receiver, Sender, unbounded};
use platform::clock::{Duration, Instant};
use platform::{folder, task};

use super::format::{Preset, ReadError, is_file_name};

const LOG_EXTENSION: &str = "txt";
const MOST_LOGS: usize = 30;
const EXTENSION: &str = "json";
const LARGEST: usize = 64 * 1024 * 1024;
const DEEPEST: usize = 8;
const BETWEEN: char = '/';

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub length: u64,
}

impl Entry {
    pub fn folder(&self) -> &str {
        split(&self.name).0
    }

    pub fn title(&self) -> &str {
        split(&self.name).1
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contents {
    pub entries: Vec<Entry>,
    pub folders: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Folder { name: String, depth: usize, count: usize, is_open: bool },
    Preset { index: usize, depth: usize },
    Found(usize),
}

pub fn split(name: &str) -> (&str, &str) {
    name.rsplit_once(BETWEEN).unwrap_or(("", name))
}

pub fn within(folder: &str, title: &str) -> String {
    if folder.is_empty() { title.to_owned() } else { format!("{folder}{BETWEEN}{title}") }
}

pub fn is_name(name: &str) -> bool {
    name.split(BETWEEN).all(is_file_name) && name.split(BETWEEN).count() <= DEEPEST
}

fn is_inside(folder: &str, parent: &str) -> bool {
    folder.strip_prefix(parent).is_some_and(|rest| rest.is_empty() || rest.starts_with(BETWEEN))
}

pub fn parents(folder: &str) -> impl Iterator<Item = &str> {
    let ends = folder.match_indices(BETWEEN).map(|(at, _)| at).chain((!folder.is_empty()).then_some(folder.len()));
    ends.map(|end| &folder[..end])
}

fn is_same(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

impl Contents {
    pub fn known_folder(&self, folder: &str) -> Option<&str> {
        self.folders.iter().map(String::as_str).find(|known| is_same(known, folder))
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| is_same(&entry.name, name))
    }

    pub fn replaced_by(&self, written: &str, chosen: Option<&str>) -> Option<&Entry> {
        self.entry(written).or_else(|| {
            let twins = || self.entries.iter().filter(|entry| !written.contains(BETWEEN) && is_same(entry.title(), written));
            twins().find(|entry| Some(entry.name.as_str()) == chosen).or_else(|| twins().next())
        })
    }

    pub fn destination(&self, written: &str, chosen: Option<&str>) -> String {
        if let Some(replaced) = self.replaced_by(written, chosen) {
            return replaced.name.clone();
        }
        let (folder, title) = split(written);
        within(self.known_folder(folder).unwrap_or(folder), title)
    }

    fn count(&self, folder: &str) -> usize {
        self.entries.iter().filter(|entry| is_inside(entry.folder(), folder)).count()
    }

    fn grow(&self, rows: &mut Vec<Row>, parent: &str, depth: usize, open: &BTreeSet<String>) {
        for folder in self.folders.iter().filter(|folder| split(folder).0 == parent) {
            let count = self.count(folder);
            let is_open = open.contains(folder);
            rows.push(Row::Folder { name: folder.clone(), depth, count, is_open });
            if is_open {
                self.grow(rows, folder, depth + 1, open);
            }
        }
        let inside = self.entries.iter().enumerate().filter(|(_, entry)| entry.folder() == parent);
        rows.extend(inside.map(|(index, _)| Row::Preset { index, depth }));
    }

    pub fn rows(&self, open: &BTreeSet<String>) -> Vec<Row> {
        let mut rows = Vec::new();
        self.grow(&mut rows, "", 0, open);
        rows
    }
}

pub enum News {
    Worked(Duration),
    Listed(io::Result<Contents>),
    Read { name: String, preset: Result<Box<Preset>, ReadError> },
    Written { name: String, result: io::Result<()> },
    Moved { from: String, to: String, result: io::Result<()> },
}

enum Task {
    List,
    Read(String),
    Write { name: String, preset: Box<Preset> },
    Move { from: String, to: String },
    Log { name: String, text: String },
    TidyLogs,
}

struct Worker {
    folder: PathBuf,
    logs: PathBuf,
    news: Sender<News>,
}

impl Worker {
    fn file(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}.{EXTENSION}"))
    }

    async fn list(&self) -> io::Result<Contents> {
        let mut contents = Contents::default();
        let mut waiting = vec![String::new()];
        while let Some(at) = waiting.pop() {
            let path = if at.is_empty() { self.folder.clone() } else { self.folder.join(&at) };
            let found = match folder::list(&path).await {
                Err(e) if !at.is_empty() => {
                    log::warn!("the folder {at} of the presets cannot be read: {e}");
                    continue;
                }
                found => found?,
            };
            for entry in found {
                let is_preset = entry.path.extension().is_some_and(|end| end.eq_ignore_ascii_case(EXTENSION));
                let title = if entry.is_folder { entry.path.file_name() } else { entry.path.file_stem() };
                let Some(name) = title.map(|title| within(&at, &title.to_string_lossy())) else { continue };
                if !entry.is_folder {
                    contents.entries.extend(is_preset.then_some(Entry { name, length: entry.length }));
                } else if is_name(&within(&name, EXTENSION)) {
                    waiting.push(name.clone());
                    contents.folders.push(name);
                }
            }
        }
        contents.entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
        contents.folders.sort_by_cached_key(|folder| folder.to_lowercase());
        Ok(contents)
    }

    async fn read(&self, name: &str) -> Result<Box<Preset>, ReadError> {
        let bytes = folder::read(&self.file(name), LARGEST).await.map_err(|e| ReadError::Unreadable(e.to_string()))?;
        self.counted(|| Preset::read(&bytes)).map(Box::new)
    }

    fn counted<T>(&self, work: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let done = work();
        if cfg!(target_arch = "wasm32") {
            let _ = self.news.send(News::Worked(start.elapsed()));
        }
        done
    }

    async fn carry(&self, from: &str, to: &str) -> io::Result<()> {
        let (from, to) = (self.file(from), self.file(to));
        if folder::find(&to).await.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        folder::write(&to, &folder::read(&from, LARGEST).await?).await?;
        folder::remove(&from).await
    }

    async fn log(&self, name: &str, text: &str) {
        let file = self.logs.join(format!("{name}.{LOG_EXTENSION}"));
        if let Err(e) = folder::write(&file, text.as_bytes()).await {
            log::warn!("the log of the presets is not saved: {e}");
        }
    }

    async fn tidy_logs(&self) {
        let found = folder::list(&self.logs).await.unwrap_or_default();
        let is_log = |path: &PathBuf| path.extension().is_some_and(|end| end == LOG_EXTENSION);
        let mut logs: Vec<_> = found.into_iter().filter(|entry| !entry.is_folder).map(|entry| entry.path).filter(is_log).collect();
        logs.sort();
        for old in logs.iter().rev().skip(MOST_LOGS) {
            if let Err(e) = folder::remove(old).await {
                log::warn!("an old log of the presets stays: {e}");
            }
        }
    }

    async fn work(self, tasks: async_channel::Receiver<Task>) {
        while let Ok(task) = tasks.recv().await {
            let news = match task {
                Task::Log { name, text } => {
                    self.log(&name, &text).await;
                    continue;
                }
                Task::TidyLogs => {
                    self.tidy_logs().await;
                    continue;
                }
                Task::List => News::Listed(self.list().await),
                Task::Read(name) => News::Read { preset: self.read(&name).await, name },
                Task::Write { name, preset } => {
                    let written = self.counted(|| preset.write());
                    News::Written { result: folder::write(&self.file(&name), &written).await, name }
                }
                Task::Move { from, to } => News::Moved { result: self.carry(&from, &to).await, from, to },
            };
            let _ = self.news.send(news);
        }
    }
}

pub struct Library {
    tasks: async_channel::Sender<Task>,
    news: Receiver<News>,
}

impl Library {
    pub fn open(folder: PathBuf, logs: PathBuf) -> Self {
        let (tasks, asked) = async_channel::unbounded();
        let (told, news) = unbounded();
        let worker = Worker { folder, logs, news: told };
        task::spawn("preset-files", async move || worker.work(asked).await);
        Self { tasks, news }
    }

    fn give(&self, task: Task) {
        let _ = self.tasks.try_send(task);
    }

    pub fn list(&self) {
        self.give(Task::List);
    }

    pub fn read(&self, name: &str) {
        self.give(Task::Read(name.to_owned()));
    }

    pub fn write(&self, name: String, preset: Preset) {
        self.give(Task::Write { name, preset: Box::new(preset) });
    }

    pub fn carry(&self, from: String, to: String) {
        self.give(Task::Move { from, to });
    }

    pub fn log(&self, name: String, text: String) {
        self.give(Task::Log { name, text });
    }

    pub fn tidy_logs(&self) {
        self.give(Task::TidyLogs);
    }

    pub fn news(&self) -> Option<News> {
        self.news.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use platform::task::block_on;

    use super::*;

    fn contents(names: &[&str], folders: &[&str]) -> Contents {
        let entries = names.iter().map(|&name| Entry { name: name.into(), length: 1 }).collect();
        Contents { entries, folders: folders.iter().map(|&folder| folder.into()).collect() }
    }

    #[test]
    fn each_folder_shows_what_is_inside_only_while_it_is_open() {
        let contents =
            contents(&["alone", "Games/maze", "Games/Old/one", "Games/Old/two", "Games2/x"], &["Empty", "Games", "Games/Old", "Games2"]);
        let folder = |name: &str, depth, count, is_open| Row::Folder { name: name.into(), depth, count, is_open };
        let preset = |index, depth| Row::Preset { index, depth };
        let rows = |open: &[&str]| contents.rows(&open.iter().map(|&folder| folder.to_owned()).collect());
        let empty = || folder("Empty", 0, 0, false);
        assert_eq!(rows(&["Games/Old"]), [empty(), folder("Games", 0, 3, false), folder("Games2", 0, 1, false), preset(0, 0)]);
        let old = |is_open| folder("Games/Old", 1, 2, is_open);
        assert_eq!(rows(&["Games"])[..4], [empty(), folder("Games", 0, 3, true), old(false), preset(1, 1)]);
        assert_eq!(rows(&["Games", "Games/Old"])[2..6], [old(true), preset(2, 2), preset(3, 2), preset(1, 1)]);
        assert_eq!(parents("a/b/c").collect::<Vec<_>>(), ["a", "a/b", "a/b/c"]);
        assert_eq!(parents("").count(), 0);
    }

    #[test]
    fn a_name_that_is_already_there_replaces_that_preset_wherever_it_is() {
        let contents = contents(&["Clocks/Door", "Games/door", "Games/maze", "alone"], &["Clocks", "Games"]);
        let to = |written: &str, chosen: Option<&str>| contents.destination(written, chosen);
        assert_eq!(to("ALONE", None), "alone");
        assert_eq!(to("maze", None), "Games/maze");
        assert_eq!((to("door", None), to("door", Some("Games/door"))), ("Clocks/Door".into(), "Games/door".into()));
        assert_eq!((to("games/door", None), to("games/new", None)), ("Games/door".into(), "Games/new".into()));
        assert_eq!((to("Clocks/maze", None), to("new", Some("Games/maze"))), ("Clocks/maze".into(), "new".into()));
        assert!(contents.replaced_by("Clocks/maze", None).is_none() && contents.replaced_by("maze", None).is_some());
    }

    #[test]
    fn a_name_may_be_inside_a_folder_and_never_outside_the_presets() {
        assert!(["door", "Games/door", "a/b/c/door"].into_iter().all(is_name));
        assert!(!["", "/door", "Games/", "../door", "a//b", "C:/door", "a\\b", "1/2/3/4/5/6/7/8/door"].into_iter().any(is_name));
    }

    #[test]
    fn a_preset_is_replaced_and_moved_without_losing_another() {
        let folder = std::env::temp_dir().join(format!("preset-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let worker = Worker { folder: folder.clone(), logs: folder.join("logs"), news: unbounded().0 };
        let file = |name: &str| std::fs::read(worker.file(name)).ok();
        block_on(async {
            for (name, text) in [("door", "1"), ("Games/door", "2"), ("maze", "3")] {
                folder::write(&worker.file(name), text.as_bytes()).await.unwrap();
            }
            assert_eq!(worker.carry("door", "Games/door").await.map_err(|e| e.kind()), Err(io::ErrorKind::AlreadyExists));
            assert_eq!((file("door"), file("Games/door")), (Some(b"1".to_vec()), Some(b"2".to_vec())));
            worker.carry("maze", "New/maze").await.unwrap();
            assert_eq!((file("maze"), file("New/maze")), (None, Some(b"3".to_vec())));
            let listed = worker.list().await.unwrap();
            assert_eq!(listed, contents(&["door", "Games/door", "New/maze"], &["Games", "New"]));
        });
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
