//! What a merge left for the user to settle: both versions of some lines, between markers.
//!
//! The lines are settled one conflict after the other in the open file, which is then staged. A file
//! that one side deleted, or that isn't text, has no markers: one side's version is taken whole.
use std::ops::Range;

use repo::merge::Doing;
use repo::{Change, Status};
use rune::{El, LineFill, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, GutterLineFill, Kit};

use crate::buffers::{As, Buffer};
use crate::edit::{Ask, Then};
use crate::history::link;
use crate::sidebar::PADDING;
use crate::source::button;
use crate::table::difference;
use crate::theme::{self, ADDED, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::work::Op;
use crate::{State, icons};

/// How high the bar above a file with conflicts is.
pub const BAR_H: f32 = 36.0;

/// One place where the versions differ, by its lines counted from 0.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    /// With the markers.
    pub all: Range<usize>,
    pub ours: Range<usize>,
    /// What both came from, if Git was set up to say so.
    pub base: Option<Range<usize>>,
    pub theirs: Range<usize>,
}

/// Whether `line` is a marker made of seven of `c`, and maybe a name.
fn is_marker(line: &str, c: char) -> bool {
    let line = line.trim_end_matches(['\r', '\n']);
    let rest = line.trim_start_matches(c);
    line.len() - rest.len() == 7 && (rest.is_empty() || rest.starts_with(' '))
}

/// The conflicts in `text`, from top to bottom. What is not a whole one is left out.
pub fn find(text: &str) -> Vec<Conflict> {
    let mut out = Vec::new();
    let (mut start, mut base, mut middle) = (None, None, None);
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if is_marker(line, '<') {
            (start, base, middle) = (Some(i), None, None);
        } else if start.is_some() && middle.is_none() && base.is_none() && is_marker(line, '|') {
            base = Some(i);
        } else if start.is_some() && middle.is_none() && is_marker(line, '=') {
            middle = Some(i);
        } else if is_marker(line, '>')
            && let (Some(from), Some(mid)) = (start.take(), middle.take())
        {
            let base = base.take();
            out.push(Conflict {
                all: from..i + 1,
                ours: from + 1..base.unwrap_or(mid),
                base: base.map(|b| b + 1..mid),
                theirs: mid + 1..i,
            });
        }
    }
    out
}

/// Whether a marker is left in `text`, be it of a whole conflict or not.
pub fn has_markers(text: &str) -> bool {
    text.lines()
        .any(|line| ['<', '>'].into_iter().any(|c| is_marker(line, c)))
}

/// What to keep of a conflict.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Keep {
    Ours,
    Theirs,
    /// Ours first.
    Both,
}

/// `text` with `c` settled.
fn settled(text: &str, c: &Conflict, keep: Keep) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let kept: &[&Range<usize>] = match keep {
        Keep::Ours => &[&c.ours],
        Keep::Theirs => &[&c.theirs],
        Keep::Both => &[&c.ours, &c.theirs],
    };
    let mut out = lines[..c.all.start].concat();
    out.extend(
        kept.iter()
            .flat_map(|r| lines[(*r).clone()].iter().copied()),
    );
    out + &lines[c.all.end..].concat()
}

/// The conflict that the line `at` is in, or else the next one, or the last.
fn nearest(all: &[Conflict], at: usize) -> Option<usize> {
    let next = all.iter().position(|c| at < c.all.end);
    next.or(all.len().checked_sub(1))
}

/// The line that the caret of `b` is in, counted from 0.
fn caret_line(b: &Buffer) -> usize {
    b.edit.text[..b.edit.focus].matches('\n').count()
}

impl State {
    /// Whether Git has the file at `path` in conflict.
    fn is_in_conflict(&self, path: &str) -> bool {
        self.statuses.get(path) == Some(&Status::Conflicted)
    }

    /// The conflicts in the text of `b`. Others may have such lines for another reason.
    pub fn conflicts_in(&self, b: &Buffer) -> Vec<Conflict> {
        if self.is_in_conflict(&b.path) {
            find(&b.edit.text)
        } else {
            Vec::new()
        }
    }

    /// Opens what a click on the conflict `c` in the changes is to show: the file at its first
    /// markers. Says whether there are any.
    pub fn open_conflict(&mut self, c: &Change, keep: bool, tx: &mut Tx) -> bool {
        let whole = c.binary || c.sides != Some([true, true]);
        if whole || !self.edits.root.join(&c.path).is_file() {
            return false;
        }
        let now = self.edits.draft(&c.path).unwrap_or(&c.new);
        let line = find(now).first().map(|c| c.all.start as u32 + 1);
        self.open(&c.path, line, keep, tx);
        true
    }

    /// Goes to the next or previous conflict in the open file, round its ends. Says whether there
    /// is one.
    pub fn step_conflict(&mut self, forward: bool, tx: &mut Tx) -> bool {
        let Some(b) = self.buffers.current() else {
            return false;
        };
        let all = self.conflicts_in(b);
        let at = caret_line(b);
        let mut starts = all.iter().map(|c| c.all.start);
        let next = if forward {
            starts.clone().find(|l| *l > at).or(starts.next())
        } else {
            let last = starts.clone().next_back();
            starts.rfind(|l| *l < at).or(last)
        };
        if let Some(line) = next {
            self.go_to_conflict(line, tx);
        }
        next.is_some()
    }

    fn go_to_conflict(&mut self, line: usize, tx: &mut Tx) {
        let view = self.buffers.view.get();
        if let Some(b) = self.buffers.current_mut() {
            b.shown = As::Source;
            let at = b.line(line as u32 + 1).start;
            b.edit.set_caret(at);
            b.edit.focused = true;
            b.reveal(at..at, view, tx);
        }
    }

    /// Settles the conflict at the caret of the open file, which can be undone, and goes to the
    /// next one.
    pub fn keep_side(&mut self, keep: Keep, tx: &mut Tx) {
        let Some(b) = self.buffers.current().filter(|b| b.locked.is_none()) else {
            return;
        };
        let all = self.conflicts_in(b);
        let Some(c) = nearest(&all, caret_line(b)).map(|i| &all[i]) else {
            return;
        };
        let new = settled(&b.edit.text, c, keep);
        let (range, with) = difference(&b.edit.text, &new);
        let with = with.to_owned();
        let line = c.all.start;
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        b.edit.set_selection(range.start, range.end);
        b.edit.insert(&with);
        let at = b.line(line as u32 + 1).start;
        b.edit.set_caret(at);
        let left = find(&new);
        self.typed();
        if let Some(i) = nearest(&left, line) {
            self.go_to_conflict(left[i].all.start, tx);
        }
        self.focus_editor(tx);
    }

    /// Saves the file at `path`, and tells Git that its conflicts are settled.
    fn mark_resolved(&mut self, path: &str, tx: &mut Tx) {
        let then = Then::Run(Op::Stage {
            paths: vec![path.to_owned()],
            check: vec![path.to_owned()],
        });
        self.save(vec![path.to_owned()], false, then, tx);
    }

    /// Asks which side's version of the whole file at `path` to take.
    pub fn choose_version(&mut self, path: &str) {
        let mut changes = self.snapshot.changes.iter();
        if let Some(c) = changes.find(|c| c.path == path && !c.staged)
            && let Some(sides) = c.sides
        {
            self.edits.ask = Some(Ask::Version(c.stamp(), sides));
        }
    }

    /// Finishes what Git is in the middle of, or asks whether to call it off.
    fn conclude(&mut self, doing: Doing, tx: &mut Tx) {
        let unsaved = self.edits.unsaved().map(str::to_owned).collect();
        self.leave(unsaved, Then::Run(Op::Continue(doing)), tx);
    }
}

/// The colours behind the lines of both versions, and beside their numbers.
pub fn fills(b: &Buffer, all: &[Conflict]) -> (Vec<LineFill>, Vec<GutterLineFill>) {
    if all.is_empty() {
        return Default::default();
    }
    let ends = b.edit.text.match_indices('\n').map(|(i, _)| i + 1);
    let starts: Vec<usize> = std::iter::once(0).chain(ends).collect();
    let (mut lines, mut gutter) = (Vec::new(), Vec::new());
    for c in all {
        let parts = [
            (c.all.start..c.ours.end, MODIFIED),
            (c.theirs.start..c.all.end, ADDED),
        ];
        for (part, color) in parts {
            let end = starts.get(part.end).copied();
            // Up to its last line, not into the one after it.
            let end = end.map_or(b.edit.text.len(), |e| e - 1);
            let fill = LineFill::new(starts[part.start], end).bg(hex(color).alpha(0.12));
            lines.push(fill.radius(0.0));
            let bar = GutterLineFill::new(part.start, part.end - 1);
            gutter.push(bar.left_bar(3.0, hex(color)));
        }
    }
    (lines, gutter)
}

/// The name that Git put on the marker at `line`.
fn name(b: &Buffer, line: usize) -> String {
    let text = &b.edit.text[b.line(line as u32 + 1)];
    let name = text.get(7..).unwrap_or_default().trim();
    let (id, rest) = name.split_once(' ').unwrap_or((name, ""));
    // A commit has its id in front, or its subject after that.
    let is_id = id.len() >= 40 && id.chars().all(|c| c.is_ascii_hexdigit());
    let name = if is_id && rest.is_empty() {
        &id[..7]
    } else if is_id {
        rest
    } else {
        name
    };
    let mut short: String = name.chars().take(24).collect();
    if short.len() < name.len() {
        short.push('\u{2026}');
    }
    short
}

/// What settles the conflicts of the open file `b`, `width` wide.
pub fn bar(s: &State, b: &Buffer, all: &[Conflict], width: f32, k: &Kit) -> Option<El> {
    if !s.is_in_conflict(&b.path) || b.locked.is_some() {
        return None;
    }
    let bar = row()
        .key("conflicts")
        .w_full()
        .h(BAR_H)
        .px(12.0)
        .gap(6.0)
        .items_center()
        .shrink_by(0.0)
        .fill(hex(PANEL));
    let said = |words: String| {
        let words = text(words.clone()).label(words);
        let words = words.font(k.ty.ui).color(hex(MUTED));
        words.truncate().min_w(0.0).shrink()
    };
    let path = b.path.clone();
    let Some(at) = nearest(all, caret_line(b)) else {
        if has_markers(&b.edit.text) {
            let why = "A marker is left that belongs to no whole conflict";
            return Some(bar.child(said(why.to_owned())));
        }
        let go = Button::new("Mark as Resolved")
            .variant(ButtonVariant::Submit)
            .on_press(move |s: &mut State, tx: &mut Tx| s.mark_resolved(&path, tx));
        return Some(
            bar.child(said("No conflicts left".to_owned()))
                .child(row().grow(1.0))
                .child(go.build(k)),
        );
    };
    let c = &all[at];
    let names = [c.all.start, c.all.end - 1].map(|line| name(b, line));
    let keep = |label: &str, name: &str, keep| {
        let label = if name.is_empty() || width < 760.0 {
            label.to_owned()
        } else {
            format!("{label} ({name})")
        };
        Button::new(label)
            .variant(ButtonVariant::Neutral)
            .on_press(move |s: &mut State, tx: &mut Tx| s.keep_side(keep, tx))
            .build(k)
    };
    let step = |label: &'static str, turn: f32, forward: bool| {
        button(label, &icons::EXPAND, move |s: &mut State, tx: &mut Tx| {
            s.step_conflict(forward, tx);
        })
        .rotate(turn)
    };
    Some(
        bar.child(said(format!("Conflict {} of {}", at + 1, all.len())))
            .child(step("Previous conflict", std::f32::consts::PI, false))
            .child(step("Next conflict", 0.0, true))
            .child(row().grow(1.0))
            .child(keep("Keep Ours", &names[0], Keep::Ours))
            .child(keep("Keep Theirs", &names[1], Keep::Theirs))
            .child(keep("Keep Both", "", Keep::Both)),
    )
}

/// What Git is in the middle of, for the sidebar.
pub fn banner(s: &State, k: &Kit) -> Option<El> {
    let doing = s.snapshot.doing?;
    let changes = s.snapshot.changes.iter();
    let left = changes.filter(|c| c.status == Status::Conflicted).count();
    let how = match left {
        0 => "All conflicts are resolved.".to_owned(),
        1 => "1 file has conflicts.".to_owned(),
        n => format!("{n} files have conflicts."),
    };
    let name = doing.name();
    let go = (left == 0).then(|| {
        link("continue", format!("Continue {name}"), k)
            .role("button")
            .on_press(move |s: &mut State, tx: &mut Tx| s.conclude(doing, tx))
    });
    let abort = link("abort", format!("Abort {name}"), k)
        .role("button")
        .on_press(move |s: &mut State, _: &mut Tx| {
            s.edits.ask = Some(Ask::Abort(doing, s.snapshot.stamps()))
        });
    Some(
        col()
            .key("doing")
            .role("status")
            .label(format!("{name} in progress"))
            .w_full()
            .px(PADDING)
            .py(8.0)
            .mb(6.0)
            .gap(4.0)
            .radius(6.0)
            .shrink_by(0.0)
            .border(1.0, hex(SEPARATOR))
            .child(
                text(format!("{name} in progress"))
                    .font(theme::strong(k))
                    .color(hex(TEXT)),
            )
            .child(text(how).font(k.ty.ui).color(hex(MUTED)).wrap())
            // Their words line up with the rest.
            .child(row().ml(-6.0).gap(4.0).children(go).child(abort)),
    )
}

/// What the question about the whole file at `path` says, by who still has it, and what can be
/// done: each with whether that is our version.
pub fn versions(
    path: &str,
    sides: [bool; 2],
    doing: Option<Doing>,
) -> (String, Vec<(&'static str, bool)>) {
    let (mut why, buttons) = match sides {
        [true, true] => (
            format!("Both sides changed {path}, and Git can\u{2019}t put them together."),
            vec![("Keep Ours", true), ("Keep Theirs", false)],
        ),
        [true, false] => (
            format!("Our side has {path}. Theirs deleted or moved it."),
            vec![("Delete the File", false), ("Keep the File", true)],
        ),
        [false, true] => (
            format!("Their side has {path}. Ours deleted or moved it."),
            vec![("Delete the File", true), ("Keep the File", false)],
        ),
        [false, false] => (
            format!("Both sides deleted or moved {path}."),
            vec![("Delete the File", true)],
        ),
    };
    if doing == Some(Doing::Rebase) {
        why += " In a rebase, ours is the branch that your commits go on top of, and theirs is your \
                commit.";
    }
    (why, buttons)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Ask;
    use crate::simulate::{Button, Scene};

    #[test]
    fn finds_markers() {
        assert!(has_markers("a\n>>>>>>> side\n") && has_markers("<<<<<<<\n"));
        assert!(!has_markers("Title\n=======\n") && !has_markers("a <<<<<<< b"));
        assert!(!has_markers("<<<<<<<< a\n") && !has_markers("<<<<<<<a\n"));
    }

    #[test]
    fn finds_both_versions_and_what_they_came_from() {
        let text = "a\n<<<<<<< HEAD\nb\nc\n=======\n>>>>>>> side\nd\r\n<<<<<<< x\r\n1\r\n||||||| 12ab\r\n0\r\n=======\r\n2\r\n>>>>>>> y";
        assert_eq!(
            find(text),
            [
                Conflict {
                    all: 1..6,
                    ours: 2..4,
                    base: None,
                    theirs: 5..5,
                },
                Conflict {
                    all: 7..14,
                    ours: 8..9,
                    base: Some(10..11),
                    theirs: 12..13,
                },
            ]
        );
        for none in [
            "",
            "Title\n=======\n",
            "<<<<<<< a\nb\n",
            "=======\n>>>>>>> a\n",
            "<<<<<<<< a\n=======\n>>>>>>>> b\n",
        ] {
            assert_eq!(find(none), [], "{none:?}");
        }
    }

    /// A merge that stopped at a conflict in "a", with "b" changed as well.
    fn merging(name: &str) -> Scene {
        let mut s = Scene::new(name);
        s.write("a", "0\n1\n2\n");
        s.write("b", "b\n");
        s.commit("start");
        s.git(&["switch", "-qc", "side"]);
        s.write("a", "0\ntheirs\n2\n");
        s.commit("theirs");
        s.git(&["switch", "-q", "main"]);
        s.write("a", "0\nours\n2\n");
        s.commit("ours");
        assert!(!s.try_git(&["merge", "side"]));
        s.write("b", "changed\n");
        s.run(|s, tx| s.show(crate::Screen::Changes, tx));
        s.work();
        s
    }

    #[test]
    fn asks_before_it_stages_markers() {
        let mut s = merging("markers");
        s.run(|s, _| s.stage(false, ""));
        assert!(
            matches!(&s.rt.state.edits.ask, Some(Ask::Markers { marked, .. }) if *marked == ["a"])
        );
        s.press(Button::StageOthers);
        s.work();
        assert_eq!(
            s.git(&["diff", "--cached", "--name-only", "--diff-filter=M"]),
            "b\n"
        );
        assert!(!s.git(&["ls-files", "-u"]).is_empty());

        s.run(|s, _| s.stage(false, "a"));
        s.press(Button::StageAnyway);
        s.work();
        assert_eq!(s.git(&["ls-files", "-u"]), "");
    }

    #[test]
    fn refuses_markers_saved_while_staging_was_queued() {
        let mut scene = merging("markers-queued");
        let text = scene.text("a");
        scene.write("a", "settled\n");
        scene.run(|s, _| s.stage(false, ""));
        assert!(scene.rt.state.edits.ask.is_none());
        scene.write("a", &text);
        scene.work();
        assert!(!scene.git(&["ls-files", "-u", "--", "a"]).is_empty());
        assert_eq!(scene.git(&["show", ":b"]), "b\n");
        assert_eq!(scene.text("a"), text);
        assert!(matches!(scene.rt.state.edits.ask, Some(Ask::Notice(..))));
    }

    #[test]
    fn leaves_conflicts_out_when_it_discards() {
        let mut s = merging("discard");
        let marked = s.text("a");
        s.run(|s, _| s.ask_to_discard("a"));
        assert!(matches!(s.rt.state.edits.ask, Some(Ask::Notice(..))));
        s.press(Button::Ok);
        s.run(|s, _| s.ask_to_discard(""));
        s.press(Button::Lose);
        s.work();
        assert_eq!((s.text("a"), s.text("b")), (marked, "b\n".to_owned()));
        assert!(!s.git(&["ls-files", "-u"]).is_empty());
    }

    fn click(s: &mut Scene, label: &str) {
        s.rt.try_click_by_role("button", label).unwrap();
        s.frames();
    }

    fn open(s: &mut Scene, path: &'static str) {
        s.run(move |s, tx| {
            s.show(crate::Screen::Changes, tx);
            s.show_change(&format!("changed/{path}"), true, tx);
        });
    }

    #[test]
    fn keeps_what_was_chosen() {
        let text = "a\n<<<<<<< x\n1\n2\n||||||| y\n0\n=======\n3\n>>>>>>> z\nb";
        let c = &find(text)[0];
        assert_eq!(settled(text, c, Keep::Ours), "a\n1\n2\nb");
        assert_eq!(settled(text, c, Keep::Theirs), "a\n3\nb");
        assert_eq!(settled(text, c, Keep::Both), "a\n1\n2\n3\nb");
        let all = [
            c.clone(),
            Conflict {
                all: 20..25,
                ..c.clone()
            },
        ];
        let near = [0, 1, 8, 9, 24, 25].map(|at| nearest(&all, at));
        assert_eq!(near, [0, 0, 0, 1, 1, 1].map(Some));
        assert_eq!(nearest(&[], 3), None);
    }

    #[test]
    fn settles_a_merge_from_the_file_to_the_commit() {
        let mut s = merging("settles");
        open(&mut s, "a");
        assert!(s.shows("Merge in progress") && !s.shows("Continue Merge"));
        assert!(s.shows("Conflict 1 of 1"));
        click(&mut s, "Keep Theirs (side)");
        assert!(s.shows("No conflicts left"));
        // It can be taken back.
        s.run(|s, _| {
            s.buffers.current_mut().unwrap().edit.undo();
            s.typed();
        });
        assert!(s.shows("Conflict 1 of 1"));
        click(&mut s, "Keep Both");
        click(&mut s, "Mark as Resolved");
        // It hears of the saved file before it is to stage it.
        s.work();
        s.work();
        assert_eq!(s.text("a"), "0\nours\ntheirs\n2\n");
        assert_eq!(s.git(&["ls-files", "-u"]), "");
        assert!(!s.shows("No conflicts left"));
        click(&mut s, "Continue Merge");
        s.work();
        assert!(!s.shows("Merge in progress"));
        assert_eq!(
            s.git(&["log", "-1", "--format=%s"]),
            "Merge branch 'side'\n"
        );
        // What was not staged is not in it.
        assert_eq!(s.git(&["status", "--porcelain"]), " M b\n");
    }

    #[test]
    fn asks_before_it_aborts() {
        let mut s = merging("aborts");
        // Git would not touch a file with other changes.
        s.git(&["checkout", "-q", "b"]);
        s.work();
        click(&mut s, "Abort Merge");
        s.press(Button::Cancel);
        assert!(s.rt.state.edits.ask.is_none() && s.shows("Merge in progress"));
        click(&mut s, "Abort Merge");
        click(&mut s, "Abort");
        s.work();
        assert!(!s.shows("Merge in progress"));
        assert_eq!(s.text("a"), "0\nours\n2\n");
    }

    #[test]
    fn takes_a_side_of_what_has_no_markers() {
        let mut s = Scene::new("whole");
        s.write("a", "1\n");
        s.commit("start");
        s.git(&["switch", "-qc", "side"]);
        s.git(&["rm", "-q", "a"]);
        s.git(&["commit", "-qm", "gone"]);
        s.git(&["switch", "-q", "main"]);
        s.write("a", "2\n");
        s.commit("changed");
        assert!(!s.try_git(&["merge", "side"]));
        s.work();
        open(&mut s, "a");
        assert!(s.rt.state.in_diff());
        click(&mut s, "Choose a version of a");
        assert!(s.shows("Keep the File"));
        click(&mut s, "Delete the File");
        s.work();
        assert!(!s.root.join("a").exists());
        assert_eq!(s.git(&["ls-files", "-u"]), "");
        assert!(s.shows("Continue Merge"));
    }

    #[test]
    fn markers_elsewhere_are_only_text() {
        let mut s = Scene::new("only-text");
        s.write("a", "1\n");
        s.commit("start");
        s.write("a", "<<<<<<< x\n1\n=======\n2\n>>>>>>> y\n");
        s.work();
        s.run(|s, tx| s.open("a", None, true, tx));
        assert!(!s.shows("Conflict 1 of 1"));
        s.run(|s, tx| s.keep_side(Keep::Ours, tx));
        assert!(s.rt.state.edits.unsaved().next().is_none());
    }
}
