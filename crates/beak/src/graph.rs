//! The last commits, and how their lines run.
use repo::git::{Commit, RefKind};
use rune::text;
use rune::{Color, Cursor, El, GrowthSpec, Path, ScrollSpec, Shape, Tx, canvas_with, col, row};
use rune_kit::Kit;

use crate::State;
use crate::theme::{ADDED, BG, MODIFIED, MUTED, RENAMED, TEXT, hex};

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

fn draw(place: &Place, hollow: bool) -> El {
    let place = place.clone();
    let x = |lane: usize| lane.min(LANES - 1) as f32 * LANE_W + LANE_W / 2.0 + 0.5;
    let shown = place.lines.iter().map(|l| l.from.max(l.to));
    let widest = shown.max().unwrap_or(0).max(place.lane).min(LANES - 1);
    canvas_with(move |[_, h], _| {
        let middle = h / 2.0;
        let mut shape = Shape::new();
        for l in &place.lines {
            let (top, bottom, own) = match l.part {
                Part::Top => (0.0, middle, l.from),
                Part::Bottom => (middle, h, l.to),
                Part::Whole => (0.0, h, l.from),
            };
            let path = curve(Path::new(), [x(l.from), top], [x(l.to), bottom], 1.5);
            shape = shape.fill_path(&path, color(own));
        }
        let circle = |r: f32| {
            let point = |i: u8| {
                let a = f32::from(i) / 24.0 * std::f32::consts::TAU;
                [x(place.lane) + r * a.cos(), middle + r * a.sin()]
            };
            Path::new().polygon((0..24).map(point).collect::<Vec<_>>())
        };
        shape = shape.fill_path(&circle(4.0), color(place.lane));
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
        .label(format!("{} by {}", c.subject, c.author))
        .help(format!(
            "{}\n{}\n{}",
            c.subject,
            c.author,
            &c.id[..10.min(c.id.len())]
        ))
        .on_press(move |s: &mut State, tx: &mut Tx| s.show_commit(&id, tx))
        .child(draw(&graph.places[i], head))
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

pub fn view(s: &State, k: &Kit) -> El {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.map_or(0, |t| t.as_secs() as i64);
    let kit = k.clone();
    let rows = col()
        .key("commits")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.commits().log.len(),
            ROW_H,
            |s: &State, i| s.commits().log[i].id.as_str().into(),
            move |s: &State, i| commit(s, i, now, &kit),
        );
    col()
        // The same for a file's history: Rune's painting fails a check if the key changes.
        .key("graph")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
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
    fn says_how_long_ago() {
        let times = [-5, 59, 60, 7_200, 90_000, 700_000, 40_000_000];
        let words = times.map(ago);
        assert_eq!(words, ["now", "now", "1m", "2h", "1d", "1w", "1y"]);
    }
}
