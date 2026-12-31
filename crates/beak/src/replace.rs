//! Replacing what a search found, in the open file or in all of them.
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use repo::search::{Place, Query};
use repo::{SaveError, search::Matcher};
use rune::{Cursor, El, Tx, row, text};
use rune_kit::Kit;

use crate::State;
use crate::edit::{Ask, Edits};
use crate::theme::{MUTED, SEPARATOR, TEXT, hex};
use crate::work::Op;

/// Matches to replace, as a search listed them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Replace {
    pub query: Query,
    pub with: String,
    pub files: Vec<(String, Vec<Place>)>,
}

/// A file before and after.
#[derive(Clone, Debug, PartialEq)]
pub struct Rewrite {
    path: String,
    old: String,
    new: String,
}

/// What replacing did, to say so and to take it back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Replaced {
    pub count: usize,
    /// Files that were written.
    pub saved: Vec<Rewrite>,
    /// Files with unsaved edits, which stay unsaved.
    pub drafts: Vec<Rewrite>,
}

impl Replaced {
    pub fn summary(&self) -> String {
        let files = self.saved.len() + self.drafts.len();
        format!(
            "Replaced {} in {files} file{}",
            self.count,
            if files == 1 { "" } else { "s" }
        )
    }
}

/// "3 results in 1 file".
pub fn amount(hits: usize, files: usize) -> String {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let (h, f) = (plural(hits), plural(files));
    format!("{hits} result{h} in {files} file{f}")
}

impl Replace {
    pub fn hits(&self) -> usize {
        self.files.iter().map(|f| f.1.len()).sum()
    }

    fn rewrite(&self, matcher: &Matcher, i: usize, old: String) -> Option<(Rewrite, usize)> {
        let (path, places) = &self.files[i];
        let with = matcher.replacement(&self.with);
        let (new, count) = matcher.replace(&old, &with, Some(places));
        let path = path.clone();
        (new != old).then_some((Rewrite { path, old, new }, count))
    }

    /// Replaces in the files under `root`, and says which ones that failed for.
    pub fn run(&self, root: &Path) -> (Replaced, Result<(), String>) {
        let matcher = match self.query.matcher() {
            Ok(matcher) => matcher,
            Err(e) => return (Replaced::default(), Err(e)),
        };
        let file = |i: usize| -> Result<Option<(Rewrite, usize)>, String> {
            let path = root.join(&self.files[i].0);
            let (old, locked) = repo::read(&path).map_err(|e| e.to_string())?;
            if let Some(why) = locked {
                return Err(why.to_owned());
            }
            let Some((file, count)) = self.rewrite(&matcher, i, old) else {
                return Ok(None);
            };
            save(&path, &file.old, &file.new)?;
            Ok(Some((file, count)))
        };
        let mut out = Replaced::default();
        let mut failed = Vec::new();
        for (i, result) in at_once(self.files.len(), file).into_iter().enumerate() {
            match result {
                Ok(Some((file, count))) => {
                    out.count += count;
                    out.saved.push(file);
                }
                Ok(None) => {}
                Err(e) => failed.push(format!("{}: {e}", self.files[i].0)),
            }
        }
        (out, all(&failed))
    }

    /// Takes the files with unsaved edits out, and replaces in those edits.
    fn run_in_drafts(&mut self, edits: &mut Edits) -> Replaced {
        let mut out = Replaced::default();
        let Ok(matcher) = self.query.matcher() else {
            return out;
        };
        for i in (0..self.files.len()).rev() {
            let Some(old) = edits.draft(&self.files[i].0).map(str::to_owned) else {
                continue;
            };
            if let Some((file, count)) = self.rewrite(&matcher, i, old) {
                edits.changed(&file.path, file.new.clone());
                out.count += count;
                out.drafts.push(file);
            }
            self.files.remove(i);
        }
        out
    }
}

/// Writes `files` back as they were, unless they changed since.
pub fn restore(root: &Path, files: &[Rewrite]) -> Result<(), String> {
    let results = at_once(files.len(), |i| {
        let f = &files[i];
        save(&root.join(&f.path), &f.new, &f.old).map_err(|e| format!("{}: {e}", f.path))
    });
    let failed: Vec<_> = results.into_iter().filter_map(Result::err).collect();
    all(&failed)
}

fn all(failed: &[String]) -> Result<(), String> {
    if failed.is_empty() {
        Ok(())
    } else {
        Err(crate::edit::some(failed))
    }
}

fn save(path: &Path, expected: &str, new: &str) -> Result<(), String> {
    repo::save(path, Some(expected), new).map_err(|e| match e {
        SaveError::Changed => "it changed in the meantime".to_owned(),
        SaveError::Io(e) => e.to_string(),
    })
}

/// Does `work` for each number below `count`, several at once: most of the time goes into
/// waiting for the disk.
fn at_once<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(count));
    std::thread::scope(|scope| {
        for _ in 0..count.min(8) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    if i >= count {
                        return;
                    }
                    let result = work(i);
                    done.lock().expect("no panic").push((i, result));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no panic");
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

impl State {
    /// Replaces what `replace` lists. Files with unsaved edits stay unsaved.
    pub fn replace(&mut self, mut replace: Replace) {
        self.search.replaced = None;
        self.search.settled = false;
        let drafts = replace.run_in_drafts(&mut self.edits);
        if !drafts.drafts.is_empty() {
            self.edited_elsewhere();
            self.search.replaced = Some(drafts);
        }
        if replace.files.is_empty() {
            self.start_search();
        } else {
            self.search.status = Ok("Replacing\u{2026}".to_owned());
            self.run(Op::Replace(replace));
        }
    }

    /// Notes what was written, once it was.
    pub fn replaced(&mut self, saved: Replaced) {
        if saved.count > 0 {
            let all = self.search.replaced.get_or_insert_default();
            all.count += saved.count;
            all.saved = saved.saved;
        }
        self.start_search();
    }

    /// Takes back the last replacing in all files.
    pub fn undo_replace(&mut self) {
        let Some(last) = self.search.replaced.take() else {
            return;
        };
        let mut kept = Vec::new();
        for file in last.drafts {
            if self.edits.text(&file.path) == Some(&file.new) {
                self.edits.changed(&file.path, file.old);
            } else {
                kept.push(format!("{}: it changed in the meantime", file.path));
            }
        }
        self.edited_elsewhere();
        self.search.settled = false;
        if !kept.is_empty() {
            let title = "Couldn\u{2019}t undo everything";
            self.edits.ask = Some(Ask::Notice(title, crate::edit::some(&kept)));
        }
        if last.saved.is_empty() {
            self.start_search();
        } else {
            self.search.status = Ok("Undoing\u{2026}".to_owned());
            self.run(Op::Restore(last.saved));
        }
    }

    /// Shows unsaved text that was not changed by typing.
    fn edited_elsewhere(&mut self) {
        self.stale = true;
        self.refresh();
        // An inline editor must not overwrite the replacement on its next edit.
        if self.view.is_some() {
            self.refill();
        }
    }
}

/// A small button with a word on it.
pub fn button(
    label: &'static str,
    help: &'static str,
    on: bool,
    k: &Kit,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let b = row()
        .key(label)
        .h(22.0)
        .px(8.0)
        .center()
        .shrink_by(0.0)
        .radius(5.0)
        .role("button")
        .label(help)
        .help(help)
        .disabled(!on)
        .fill(hex(if on { SEPARATOR } else { "#1d1d1d" }))
        .on_press(run)
        .child(
            text(label)
                .font(k.ty.small)
                .color(hex(if on { TEXT } else { MUTED })),
        );
    if on {
        b.hover(hex("#3a3a3a")).cursor(Cursor::Pointer)
    } else {
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn replaces_in_files_and_takes_it_back() {
        let root = std::env::temp_dir().join(format!("viewer-replace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let read = |name: &str| fs::read_to_string(root.join(name)).unwrap();
        fs::write(root.join("a"), "one one\r\none\r\n").unwrap();
        fs::write(root.join("b"), "one\n").unwrap();
        fs::write(root.join("mixed"), "one\r\n\n").unwrap();
        let query = Query {
            text: "one".into(),
            ..Default::default()
        };
        let replace = Replace {
            query,
            with: "two".into(),
            files: vec![
                ("a".into(), vec![(1, 4), (2, 0)]),
                ("b".into(), vec![(1, 0)]),
                ("mixed".into(), vec![(1, 0)]),
                ("gone".into(), vec![(1, 0)]),
            ],
        };
        let (done, failed) = replace.run(&root);
        assert_eq!((done.count, done.saved.len()), (3, 2));
        assert_eq!(read("a"), "one two\r\ntwo\r\n");
        assert_eq!(read("b"), "two\n");
        assert_eq!(read("mixed"), "one\r\n\n");
        let failed = failed.unwrap_err();
        assert!(failed.contains("mixed: it mixes") && failed.contains("gone: "));

        // A file that was edited afterwards keeps its edits.
        fs::write(root.join("b"), "two!\n").unwrap();
        assert!(restore(&root, &done.saved).unwrap_err().starts_with("b: "));
        assert_eq!(read("a"), "one one\r\none\r\n");
        assert_eq!(read("b"), "two!\n");
        fs::remove_dir_all(&root).unwrap();
    }
}
