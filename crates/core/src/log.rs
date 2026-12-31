//! Local structured logging: one JSON object per line, one file per day. Nothing leaves the machine.

use std::collections::VecDeque;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local};
use serde::Serialize;

const KEEP_DAYS: u64 = 14;
const KEEP_ENTRIES: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Info => "Info",
            Self::Warn => "Warn",
            Self::Error => "Error",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub time: DateTime<Local>,
    pub level: Level,
    pub category: String,
    pub message: String,
    pub exception: Option<String>,
}

/// The line format of the log files.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Line<'a> {
    time: String,
    level: u8,
    category: &'a str,
    message: &'a str,
    exception: Option<&'a str>,
}

type Listener = Arc<dyn Fn(&Entry) + Send + Sync>;

#[derive(Default)]
struct State {
    directory: Option<PathBuf>,
    recent: VecDeque<Entry>,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn initialize(directory: &Path) {
    let mut state = state();
    let _ = std::fs::create_dir_all(directory);
    state.directory = Some(directory.to_path_buf());

    let limit = SystemTime::now() - Duration::from_secs(KEEP_DAYS * 24 * 60 * 60);
    let Ok(entries) = std::fs::read_dir(directory) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.starts_with("novadroid-") || !name.ends_with(".log") {
            continue;
        }
        if entry.metadata().and_then(|m| m.modified()).is_ok_and(|modified| modified < limit) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn file_in(directory: &Path) -> PathBuf {
    directory.join(format!("novadroid-{}.log", Local::now().format("%Y%m%d")))
}

pub fn current_file() -> Option<PathBuf> {
    state().directory.as_deref().map(file_in)
}

pub fn snapshot() -> Vec<Entry> {
    state().recent.iter().cloned().collect()
}

/// Calls `listener` for every entry written from now on.
pub fn subscribe(listener: impl Fn(&Entry) + Send + Sync + 'static) -> u64 {
    let mut state = state();
    state.next_listener += 1;
    let id = state.next_listener;
    state.listeners.push((id, Arc::new(listener)));
    id
}

pub fn unsubscribe(id: u64) {
    state().listeners.retain(|(listener, _)| *listener != id);
}

pub fn debug(category: &str, message: impl AsRef<str>) {
    write(Level::Debug, category, message.as_ref(), None);
}

pub fn info(category: &str, message: impl AsRef<str>) {
    write(Level::Info, category, message.as_ref(), None);
}

pub fn warn(category: &str, message: impl AsRef<str>) {
    write(Level::Warn, category, message.as_ref(), None);
}

pub fn error(category: &str, message: impl AsRef<str>) {
    write(Level::Error, category, message.as_ref(), None);
}

pub fn warn_with(category: &str, message: impl AsRef<str>, cause: impl AsRef<str>) {
    write(Level::Warn, category, message.as_ref(), Some(cause.as_ref()));
}

pub fn error_with(category: &str, message: impl AsRef<str>, cause: impl AsRef<str>) {
    write(Level::Error, category, message.as_ref(), Some(cause.as_ref()));
}

/// The engine's error text can quote the access token it was given; logs must never hold it.
pub(crate) fn scrub(text: &str) -> String {
    static TOKEN: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"Bearer\s+[A-Za-z0-9+/=_\-.]+").expect("a valid pattern"));
    TOKEN.replace_all(text, "Bearer ***").into_owned()
}

fn write(level: Level, category: &str, message: &str, exception: Option<&str>) {
    let entry = Entry {
        time: Local::now(),
        level,
        category: category.to_string(),
        message: scrub(message),
        exception: exception.map(scrub),
    };
    let listeners: Vec<Listener> = {
        let mut state = state();
        state.recent.push_back(entry.clone());
        while state.recent.len() > KEEP_ENTRIES {
            state.recent.pop_front();
        }
        if let Some(directory) = &state.directory {
            let line = Line {
                time: crate::text::iso(entry.time.fixed_offset()),
                level: level as u8,
                category: &entry.category,
                message: &entry.message,
                exception: entry.exception.as_deref(),
            };
            if let Ok(json) = serde_json::to_string(&line) {
                let file = std::fs::OpenOptions::new().create(true).append(true).open(file_in(directory));
                if let Ok(mut file) = file {
                    let _ = file.write_all(format!("{json}\r\n").as_bytes());
                }
            }
        }
        state.listeners.iter().map(|(_, l)| l.clone()).collect()
    };
    for listener in listeners {
        listener(&entry);
    }
}
