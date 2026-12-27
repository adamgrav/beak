//! The last commits, how their lines run, and the files of the one that is open.
use std::rc::Rc;

use repo::git::{Commit, RefKind};
use rune::text;
use rune::{
    Color, Cursor, El, GrowthSpec, Path, ScrollPos, ScrollSpec, Shape, Tx, canvas_with, col, icon,
    row,
};
use rune_kit::Kit;

use crate::diff_tabs::View;
use crate::sidebar::{badge, reviewed};
use crate::source::{Shown, button};
use crate::theme::{ADDED, BG, MODIFIED, MUTED, RENAMED, TEXT, hex};
use crate::{State, icons};

const ROW_H: f32 = 24.0;
const LANE_W: f32 = 12.0;
/// Further lanes are drawn over the last one.
const LANES: usize = 8;

/// A line from one lane at the top of a row, or its middle, to another at the bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    from: usize,
    to: usize,
    /// Which half of the row it crosses, or both.
    part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    /// To the commit.
    Top,
    /// From the commit.
    Bottom,
    Whole,
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    lane: usize,
    lines: Vec<Line>,
}

/// Where each commit stands. A lane is a line of history that waits for its next commit.
fn places(log: &[Commit]) -> Vec<Place> {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let free = |lanes: &mut Vec<Option<&str>>| {
        lanes.iter().position(Option::is_none).unwrap_or_else(|| {
            lanes.push(None);
            lanes.len() - 1
        })
    };
    log.iter()
        .map(|c| {
            let waiting = lanes.iter().position(|l| *l == Some(&c.id));
            let lane = waiting.unwrap_or_else(|| free(&mut lanes));
            let mut lines = Vec::new();
            for (i, l) in lanes.iter_mut().enumerate() {
                if l.is_some_and(|id| id == c.id) {
                    lines.push(Line {
                        from: i,
                        to: lane,
                        part: Part::Top,
                    });
                    *l = None;
                } else if l.is_some() {
                    lines.push(Line {
                        from: i,
                        to: i,
                        part: Part::Whole,
                    });
                }
            }
            for (n, parent) in c.parents.iter().enumerate() {
                let to = lanes.iter().position(|l| *l == Some(parent));
                // The first line goes straight on, unless there is one further left to join.
                let to = to.filter(|to| n > 0 || *to < lane).unwrap_or_else(|| {
                    let to = if n == 0 { lane } else { free(&mut lanes) };
                    lanes[to] = Some(parent);
                    to
                });
                lines.push(Line {
                    from: lane,
                    to,
                    part: Part::Bottom,
                });
            }
            while lanes.last().is_some_and(Option::is_none) {
                lanes.pop();
            }
            Place { lane, lines }
        })
        .collect()
}

fn color(lane: usize) -> Color {
    hex([MODIFIED, RENAMED, ADDED, "#d568ea", "#ff855e", "#68cdf2"][lane % 6])
}

/// The commits with their places in the graph.
#[derive(Default)]
pub struct Graph {
    pub log: Vec<Commit>,
    places: Vec<Place>,
}

impl Graph {
    pub fn new(log: Vec<Commit>) -> Graph {
        Graph {
            places: places(&log),
            log,
        }
    }

    /// For commits that are some out of a longer line.
    pub fn in_line(mut log: Vec<Commit>) -> Graph {
        let next: Vec<_> = log.iter().skip(1).map(|c| c.id.clone()).collect();
        let mut next = next.into_iter();
        for c in &mut log {
            c.parents = next.next().into_iter().collect();
        }
        Graph::new(log)
    }
}

/// A curve from `a` down to `b`, `width` points wide.
fn curve(mut path: Path, a: [f32; 2], b: [f32; 2], width: f32) -> Path {
    const STEPS: usize = 10;
    let half = width / 2.0;
    let at = |i: usize| {
        let t = i as f32 / STEPS as f32;
        // Upright at both ends.
        let across = t * t * (3.0 - 2.0 * t);
        [a[0] + (b[0] - a[0]) * across, a[1] + (b[1] - a[1]) * t]
    };
    if a[0] == b[0] {
        return path.polygon(vec![
            [a[0] - half, a[1]],
            [a[0] + half, a[1]],
            [a[0] + half, b[1]],
            [a[0] - half, b[1]],
        ]);
    }
    let points: Vec<_> = (0..=STEPS).map(at).collect();
    let side = |i: usize, by: f32| {
        let (p, q) = (points[i.saturating_sub(1)], points[(i + 1).min(STEPS)]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let length = dx.hypot(dy);
        [
            points[i][0] - dy / length * by,
            points[i][1] + dx / length * by,
        ]
    };
    let there = (0..=STEPS).map(|i| side(i, half));
    let back = (0..=STEPS).rev().map(|i| side(i, -half));
    path = path.polygon(there.chain(back).collect::<Vec<_>>());
    path
}

/// A row of the list.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Commit(usize),
    /// A file of the commit that is open.
    File(usize),
}

/// The row at `i`, with `files` of them below the commit `open`.
fn row_at(i: usize, open: Option<(usize, usize)>) -> Row {
    match open {
        Some((at, files)) if i > at + files => Row::Commit(i - files),
        Some((at, _)) if i > at => Row::File(i - at - 1),
        _ => Row::Commit(i),
    }
}

impl Place {
    /// The lines that go on below it, for the rows between this commit and the next.
    fn below(&self) -> Vec<Line> {
        let mut lanes: Vec<_> = self.lines.iter().filter(|l| l.part != Part::Top).collect();
        lanes.sort_by_key(|l| l.to);
        lanes.dedup_by_key(|l| l.to);
        let line = |l: &Line| Line {
            from: l.to,
            to: l.to,
            part: Part::Whole,
        };
        lanes.into_iter().map(line).collect()
    }
}

/// Draws `lines` through a row and, if given, the dot of a commit: its lane, and whether it is
/// hollow.
fn draw(lines: Vec<Line>, dot: Option<(usize, bool)>) -> El {
    let x = |lane: usize| lane.min(LANES - 1) as f32 * LANE_W + LANE_W / 2.0 + 0.5;
    let shown = lines.iter().map(|l| l.from.max(l.to));
    let widest = shown.chain(dot.map(|d| d.0)).max().unwrap_or(0);
    let widest = widest.min(LANES - 1);
    canvas_with(move |[_, h], _| {
        let middle = h / 2.0;
        let mut shape = Shape::new();
        for l in &lines {
            let (top, bottom, own) = match l.part {
                Part::Top => (0.0, middle, l.from),
                Part::Bottom => (middle, h, l.to),
                Part::Whole => (0.0, h, l.from),
            };
            let path = curve(Path::new(), [x(l.from), top], [x(l.to), bottom], 1.5);
            shape = shape.fill_path(&path, color(own));
        }
        let Some((lane, hollow)) = dot else {
            return shape;
        };
        let circle = |r: f32| {
            let point = |i: u8| {
                let a = f32::from(i) / 24.0 * std::f32::consts::TAU;
                [x(lane) + r * a.cos(), middle + r * a.sin()]
            };
            Path::new().polygon((0..24).map(point).collect::<Vec<_>>())
        };
        shape = shape.fill_path(&circle(4.0), color(lane));
        if hollow {
            shape = shape.fill_path(&circle(2.25), hex(BG));
        }
        shape
    })
    .w((widest + 1) as f32 * LANE_W + 2.0)
    .h(ROW_H)
    .shrink_by(0.0)
}

/// How long ago, in the largest unit that fits.
pub fn ago(seconds: i64) -> String {
    let units = [
        (31_557_600, "y"),
        (2_629_800, "mo"),
        (604_800, "w"),
        (86_400, "d"),
        (3_600, "h"),
        (60, "m"),
    ];
    let fit = units.iter().find(|(size, _)| seconds >= *size);
    fit.map_or("now".to_owned(), |(size, unit)| {
        format!("{}{unit}", seconds / size)
    })
}

fn commit(s: &State, i: usize, now: i64, k: &Kit) -> El {
    let graph = s.commits();
    let c = &graph.log[i];
    let on = s
        .commit
        .as_ref()
        .is_some_and(|shown| shown.about.id == c.id);
    let id = c.id.clone();
    let head = c.refs.iter().any(|r| r.kind == RefKind::Head);
    let mut out = row()
        .w_full()
        .h(ROW_H)
        .pl(4.0)
        .pr(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .cursor(Cursor::Pointer)
        .role("option")
        .a11y_selected(on)
        .expanded(on)
        .label(format!("{} by {}", c.subject, c.author))
        .help(format!(
            "{}\n{}\n{}",
            c.subject,
            c.author,
            &c.id[..10.min(c.id.len())]
        ))
        .on_press(move |s: &mut State, tx: &mut Tx| s.show_commit(&id, tx))
        .child(draw(
            graph.places[i].lines.clone(),
            Some((graph.places[i].lane, head)),
        ))
        .child(
            text(c.subject.clone())
                .font(k.ty.ui)
                .color(hex(if on || head { TEXT } else { MUTED }))
                .truncate()
                .shrink()
                .grow(1.0),
        );
    for r in &c.refs {
        let tint = match r.kind {
            RefKind::Head => MODIFIED,
            RefKind::Branch => ADDED,
            RefKind::Remote => "#9d6afb",
            RefKind::Tag => RENAMED,
        };
        out = out.child(
            row()
                .h(16.0)
                .px(5.0)
                .max_w(90.0)
                .items_center()
                .radius(4.0)
                .fill(hex(tint).alpha(0.2))
                .child(
                    text(r.name.clone())
                        .font(k.ty.small)
                        .color(hex(tint))
                        .truncate()
                        .shrink(),
                ),
        );
    }
    let shown = s.commit.as_ref().filter(|_| on && s.history.is_none());
    out = out.children(shown.map(|shown| {
        let shown = shown.clone();
        let label = "Show all on one page";
        button(label, &icons::ALL, move |s, tx| {
            s.open_diff(View::all(Some(shown.clone())), true, tx);
        })
    }));
    out = out.child(
        text(ago(now - c.time))
            .font(k.ty.small)
            .color(hex(MUTED))
            .shrink_by(0.0),
    );
    if on {
        out.fill(hex("#19283c99"))
    } else {
        out.hover(hex("#19283c59"))
    }
}

/// A file that `shown` changed, with `lead` before it.
pub fn file_row(s: &State, shown: &Rc<Shown>, i: usize, lead: Option<El>, k: &Kit) -> El {
    let c = &shown.changes[i];
    let (folder, name) = c.path.rsplit_once('/').unwrap_or(("", &c.path));
    let (glyph, tint) = icons::for_path(&c.path);
    let help = match &c.old_path {
        Some(old) => format!("{old} \u{2192} {}", c.path),
        None => c.path.clone(),
    };
    let view = View::of(Some(shown.clone()), c);
    let kept = view.clone();
    let key = view.key();
    let on = s.front_diff().is_some_and(|b| b.path == key);
    let file = row()
        .w_full()
        .h(ROW_H)
        .pl(4.0)
        .pr(4.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .cursor(Cursor::Pointer)
        .role("option")
        .a11y_selected(on)
        .label(c.path.clone())
        .help(help)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.show_diff(view.clone(), false, tx);
        })
        .on_double_press(move |s: &mut State, tx: &mut Tx| s.show_diff(kept.clone(), true, tx))
        .children(lead)
        .child(row().shrink_by(0.0).child(icon(glyph, 16.0).color(tint)))
        .child(
            text(name.to_owned())
                .font(k.ty.ui)
                .color(hex(if s.reviewed.has(c) { MUTED } else { TEXT }))
                .truncate()
                .min_w(0.0)
                .shrink_by(crate::LAST),
        )
        .child(
            text(folder.to_owned())
                .font(k.ty.small)
                .color(hex(MUTED))
                .truncate()
                .min_w(0.0)
                .shrink()
                .grow(1.0),
        )
        .children(s.reviewed.has(c).then(|| reviewed(k)))
        .children(badge(Some(c.status), false, k));
    if on {
        file.fill(hex("#19283c99"))
    } else {
        file.hover(hex("#19283c59"))
    }
}

impl State {
    /// The commit whose files are listed below it, and its place among those listed.
    fn open_commit(&self) -> Option<(usize, &Rc<Shown>)> {
        // Of a file's history, that file goes without saying.
        let shown = self.commit.as_ref().filter(|_| self.history.is_none())?;
        let at = self.commits().log.iter();
        let at = at.clone().position(|c| c.id == shown.about.id)?;
        Some((at, shown))
    }

    /// Where the rows of files are in the list, and how many.
    fn file_rows(&self) -> Option<(usize, usize)> {
        self.open_commit().map(|(at, c)| (at, c.changes.len()))
    }

    /// Does `f`, which may open or close a commit, and leaves the rows below where they are if the
    /// ones that come or go are above what was clicked.
    pub fn keep_commits_still(&mut self, f: impl FnOnce(&mut State)) {
        let before = self.file_rows();
        f(self);
        if let (Some((old, files)), Some((new, _))) = (before, self.file_rows())
            && old < new
        {
            let to = self.source.graph_at.get() - files as f32 * ROW_H;
            self.source.graph_to = Some(to.max(0.0));
        }
    }
}

pub fn view(s: &State, k: &Kit) -> El {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.map_or(0, |t| t.as_secs() as i64);
    let kit = k.clone();
    let open = s.file_rows();
    let rows = col()
        .key("commits")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.commits().log.len() + open.map_or(0, |(_, files)| files),
            ROW_H,
            move |s: &State, i| match (row_at(i, open), s.open_commit()) {
                (Row::Commit(i), _) => s.commits().log[i].id.as_str().into(),
                (Row::File(i), Some((_, c))) => {
                    format!("{}/{}", c.about.id, c.changes[i].path).into()
                }
                (Row::File(i), None) => format!("file-{i}").into(),
            },
            move |s: &State, i| match (row_at(i, open), s.open_commit()) {
                (Row::Commit(i), _) => commit(s, i, now, &kit),
                (Row::File(i), Some((at, c))) => {
                    let lead = draw(s.commits().places[at].below(), None);
                    file_row(s, c, i, Some(lead), &kit)
                }
                (Row::File(_), None) => row(),
            },
        );
    let scrolled = s.source.graph_at.clone();
    col()
        // The same for a file's history: Rune's painting fails a check if the key changes.
        .key("graph")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .chain_scroll_offset(move |at: ScrollPos| scrolled.set(at.offset[1].max(0.0)))
        .role("listbox")
        .label("Commits")
        .child(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(commits: &[(&str, &str)]) -> Vec<Commit> {
        let commit = |(id, parents): &(&str, &str)| Commit {
            id: (*id).to_owned(),
            parents: parents.split_whitespace().map(str::to_owned).collect(),
            refs: Vec::new(),
            author: String::new(),
            time: 0,
            subject: String::new(),
        };
        commits.iter().map(commit).collect()
    }

    #[test]
    fn a_merge_opens_a_lane_until_the_branches_meet() {
        use Part::{Bottom, Top, Whole};
        let got = places(&log(&[("m", "a b"), ("b", "r"), ("a", "r"), ("r", "")]));
        let got: Vec<_> = got
            .iter()
            .map(|p| {
                let lines = p.lines.iter().map(|l| (l.from, l.to, l.part));
                (p.lane, lines.collect::<Vec<_>>())
            })
            .collect();
        assert_eq!(
            got,
            [
                (0, vec![(0, 0, Bottom), (0, 1, Bottom)]),
                (1, vec![(0, 0, Whole), (1, 1, Top), (1, 1, Bottom)]),
                (0, vec![(0, 0, Top), (1, 1, Whole), (0, 0, Bottom)]),
                (0, vec![(0, 0, Top), (1, 0, Top)]),
            ]
        );
    }

    #[test]
    fn a_line_of_commits_stays_in_its_lane() {
        let got = places(&log(&[("c", "b"), ("b", "a"), ("a", "")]));
        assert!(got.iter().all(|p| p.lane == 0));
    }

    #[test]
    fn lists_files_below_their_commit() {
        use Row::{Commit, File};
        let rows = |open| (0..5).map(|i| row_at(i, open)).collect::<Vec<_>>();
        assert_eq!(rows(None), [0, 1, 2, 3, 4].map(Commit));
        assert_eq!(
            rows(Some((1, 2))),
            [Commit(0), Commit(1), File(0), File(1), Commit(2)]
        );
        assert_eq!(rows(Some((1, 0))), [0, 1, 2, 3, 4].map(Commit));
    }

    #[test]
    fn lines_go_on_between_a_commit_and_the_next() {
        let lanes = |p: &Place| p.below().iter().map(|l| l.from).collect::<Vec<_>>();
        let got = places(&log(&[("m", "a b"), ("b", "r"), ("a", "r"), ("r", "")]));
        let got: Vec<_> = got.iter().map(lanes).collect();
        assert_eq!(got, [vec![0, 1], vec![0, 1], vec![0, 1], vec![]]);
    }

    #[test]
    fn says_how_long_ago() {
        let times = [-5, 59, 60, 7_200, 90_000, 700_000, 40_000_000];
        let words = times.map(ago);
        assert_eq!(words, ["now", "now", "1m", "2h", "1d", "1w", "1y"]);
    }
}
