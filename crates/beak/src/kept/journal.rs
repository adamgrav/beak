//! Only the writer and the launcher holding the old run's lock touch these files.
//! A transfer is recoverable as a whole after its receipt is published, even if
//! Beak exits before either of the two individual window files is replaced.
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, de};

use super::Kept;

type Windows = BTreeMap<String, Box<Kept>>;
const MOVING: &str = "transfer-v1";

pub(crate) fn write(path: &Path, value: &impl Serialize) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let (temp, file) = loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!(".writing-{}-{n}", std::process::id()));
        match options.open(&temp) {
            Ok(f) => break (temp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    };
    let publish = || -> io::Result<()> {
        let mut out = BufWriter::with_capacity(64 * 1024, file);
        serde_json::to_writer(&mut out, value)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        fs::rename(&temp, path)
    };
    if let Err(e) = publish() {
        let _ = fs::remove_file(temp);
        return Err(e);
    }
    sync_dir(dir)
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// Also sync on retry. A previous removal can be visible even when
/// flushing its directory failed.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let absent = match fs::remove_file(path) {
        Ok(()) => false,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => return Err(e),
    };
    match sync_dir(dir) {
        Err(e) if absent && e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn save(dir: &Path, name: &str, window: &Kept) -> io::Result<()> {
    let path = dir.join(format!("{name}.json"));
    if window.is_empty() {
        remove(&path)
    } else {
        write(&path, window)
    }
}

fn finish(dir: &Path, windows: &Windows) -> io::Result<()> {
    // Only keys assigned by Beak can name a journal.
    let valid = |k: &str| {
        k == "main"
            || k.strip_prefix("window-")
                .is_some_and(|n| !n.starts_with(['0', '+']) && n.parse::<u64>().is_ok())
    };
    if windows.is_empty() || !windows.keys().all(|k| valid(k)) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    for dirty in [true, false] {
        for (name, window) in windows {
            if window.drafts.is_empty() != dirty {
                save(dir, name, window)?;
            }
        }
    }
    remove(&dir.join(MOVING))
}

/// Deserializing straight into a map would silently overwrite a duplicate
/// key. Both formats must describe exactly one result per window.
struct Receipt;

impl<'de> de::Visitor<'de> for Receipt {
    type Value = Windows;

    fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        out.write_str("a window map or a legacy list of numbered windows")
    }

    fn visit_map<A: de::MapAccess<'de>>(self, mut entries: A) -> Result<Windows, A::Error> {
        let mut windows = Windows::new();
        while let Some((key, window)) = entries.next_entry()? {
            if windows.insert(key, window).is_some() {
                return Err(A::Error::custom("duplicate window"));
            }
        }
        Ok(windows)
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, mut entries: A) -> Result<Windows, A::Error> {
        #[derive(Deserialize)]
        struct Moved {
            number: std::num::NonZeroU32,
            kept: Box<Kept>,
        }
        let mut windows = Windows::new();
        while let Some(Moved { number, kept }) = entries.next_element()? {
            if windows.insert(format!("window-{number}"), kept).is_some() {
                return Err(A::Error::custom("duplicate window"));
            }
        }
        Ok(windows)
    }
}

pub(super) fn recover(dir: &Path) -> io::Result<()> {
    let file = match File::open(dir.join(MOVING)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut reader = serde_json::Deserializer::from_reader(io::BufReader::new(file));
    let changes = reader.deserialize_any(Receipt)?;
    reader.end()?;
    finish(dir, &changes)
}

pub(super) struct Journal {
    dir: PathBuf,
    written: Windows,
    pending: Windows,
}

impl Journal {
    pub(super) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            written: Windows::new(),
            pending: Windows::new(),
        }
    }

    pub(super) fn put(&mut self, key: String, window: Box<Kept>, force: bool) -> io::Result<()> {
        if let Some(old) = self.pending.get_mut(&key) {
            *old = window;
            return self.flush();
        }
        if !force && self.written.get(&key) == Some(&window) {
            return Ok(());
        }
        self.written.remove(&key);
        save(&self.dir, &key, &window)?;
        if !window.is_empty() {
            self.written.insert(key, window);
        }
        Ok(())
    }

    pub(super) fn together(&mut self, changes: [(String, Box<Kept>); 2]) -> io::Result<()> {
        for (key, window) in changes {
            self.written.remove(&key);
            self.pending.insert(key, window);
        }
        self.flush()
    }

    fn flush(&mut self) -> io::Result<()> {
        write(&self.dir.join(MOVING), &self.pending)?;
        finish(&self.dir, &self.pending)?;
        self.pending.retain(|_, kept| !kept.is_empty());
        self.written.append(&mut self.pending);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kept::{Draft, Tab, begin_in, fresh_dir};

    fn draft(text: &str) -> Box<Kept> {
        Box::new(Kept {
            root: "/code".into(),
            tabs: vec![Tab {
                path: "a".into(),
                ..Tab::default()
            }],
            drafts: vec![Draft::of(("a", "old", text))],
            ..Kept::default()
        })
    }

    fn two() -> [(String, Box<Kept>); 2] {
        [
            ("main".into(), Box::default()),
            ("window-1".into(), draft("newer")),
        ]
    }

    #[test]
    fn replays_each_interruption_during_a_move_once() {
        for count in 0..=2 {
            let all = fresh_dir(&std::env::temp_dir()).unwrap();
            let (old, lock, _) = begin_in(&all).unwrap();
            save(&old, "main", &draft("before")).unwrap();
            write(&old.join(MOVING), &Windows::from(two())).unwrap();
            for (name, state) in two().into_iter().rev().take(count) {
                save(&old, &name, &state).unwrap();
            }
            lock.unlock().unwrap();
            drop(lock);
            for _ in 0..2 {
                let (_, lock, found) = begin_in(&all).unwrap();
                lock.unlock().unwrap();
                assert_eq!(found.len(), 1);
                assert_eq!(found[0].kept, *draft("newer"));
            }
            fs::remove_dir_all(all).unwrap();
        }
    }

    #[test]
    fn later_changes_and_close_cannot_erase_the_only_recoverable_copy() {
        let all = fresh_dir(&std::env::temp_dir()).unwrap();
        let (old, lock, _) = begin_in(&all).unwrap();
        let mut j = Journal::new(old.clone());
        let target = old.join("window-1.json");
        j.put("main".into(), draft("before"), false).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(j.together(two()).is_err());
        assert!(j.put("main".into(), Box::default(), true).is_err());
        assert!(j.put("window-1".into(), draft("latest"), false).is_err());
        assert!(old.join(MOVING).is_file() && old.join("main.json").is_file());
        lock.unlock().unwrap();
        drop((j, lock));
        fs::remove_dir(target).unwrap();
        let (_, lock, found) = begin_in(&all).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kept, *draft("latest"));
        drop(lock);
        fs::remove_dir_all(all).unwrap();
    }

    #[test]
    fn validates_the_entire_receipt_before_touching_either_original() {
        let dir = fresh_dir(&std::env::temp_dir()).unwrap();
        let main = dir.join("main.json");
        let receipt = dir.join(MOVING);
        write(&main, &draft("keep")).unwrap();
        let old = fs::read(&main).unwrap();
        for bad in [
            r#"{"main":{},"main":{}}"#,
            r#"{"main":{},"window-0":{}}"#,
            r#"{"main":{},"window-02":{}}"#,
            r#"{"main":{},"window-+1":{}}"#,
            r#"{"main":{},"window-18446744073709551616":{}}"#,
            r#"{"main":{},"window-1":{"tabs":"oops"}}"#,
            r#"{"main":{}}junk"#,
            r#"[{"number":1,"kept":{}},{"number":1,"kept":{}}]"#,
            r#"[{"number":0,"kept":{}}]"#,
            "{}",
            "[]",
        ] {
            fs::write(&receipt, bad).unwrap();
            assert!(recover(&dir).is_err(), "{bad}");
            assert_eq!(fs::read(&main).unwrap(), old);
            assert_eq!(fs::read_to_string(&receipt).unwrap(), bad);
        }
        let legacy = serde_json::json!([{"number": 2, "kept": draft("after")}]);
        write(&receipt, &legacy).unwrap();
        recover(&dir).unwrap();
        assert_eq!(fs::read(&main).unwrap(), old);
        assert_eq!(
            serde_json::from_slice::<Kept>(&fs::read(dir.join("window-2.json")).unwrap()).unwrap(),
            *draft("after")
        );
        assert!(!receipt.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_receipt_keeps_original_and_a_retry_uses_the_new_snapshot() {
        let dir = fresh_dir(&std::env::temp_dir()).unwrap();
        let mut j = Journal::new(dir.clone());
        let source = dir.join("main.json");
        let target = dir.join("window-1.json");
        let block = dir.join(MOVING);
        j.put("main".into(), draft("old"), false).unwrap();
        fs::create_dir(&block).unwrap();
        assert!(j.together(two()).is_err());
        assert!(j.put("main".into(), Box::default(), false).is_err());
        assert!(source.is_file() && !target.exists());
        fs::remove_dir(&block).unwrap();
        j.put("window-1".into(), draft("after"), false).unwrap();
        assert!(!source.exists() && !block.exists());
        let seen: Kept = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
        assert_eq!(seen, *draft("after"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retries_the_same_snapshot_after_an_error_and_checks_the_final_write() {
        let dir = fresh_dir(&std::env::temp_dir()).unwrap();
        let target = dir.join("main.json");
        let other = dir.join("main.new");
        fs::write(&other, b"other").unwrap();
        let mut j = Journal::new(dir.clone());
        fs::create_dir(&target).unwrap();
        assert!(j.put("main".into(), draft("same"), false).is_err());
        fs::remove_dir(&target).unwrap();
        j.put("main".into(), draft("same"), false).unwrap();
        fs::remove_file(&target).unwrap();
        j.put("main".into(), draft("same"), true).unwrap();
        assert!(target.is_file());
        assert_eq!(fs::read(other).unwrap(), b"other");
        fs::remove_dir_all(dir).unwrap();
    }
}
