//! The Rune side: the repository's changes in `rune-kit`'s tree and diff, dressed in Pierre's
//! dark palette.
mod changes;
mod edit;
mod icons;
mod sidebar;
mod theme;

use repo::{Change, Status};
use rune::{App, AppSpec, Chrome, Cx, El, KeyEvent, QuitResponse, Tx, col, row, text};
use rune_kit::diff::{DiffMode, DiffOptions, DiffState, FileDiff};
use rune_kit::{FileNode, FileTree, Kit, PaneState, SplitView, TreeModel};

use edit::{Edits, Then};
use theme::{BG, MUTED, PANEL, TEXT, hex, kit};

const BAR_H: f32 = 40.0;

struct State {
    title: String,
    branch: String,
    summary: String,
    error: Option<String>,
    files: TreeModel<FileNode<Status>>,
    /// The folder chosen in a row that shows several as one.
    folder: Option<String>,
    diff: DiffState,
    edits: Edits,
    sidebar: PaneState,
}

fn diff_options() -> DiffOptions {
    DiffOptions::new().context(4)
}

fn file_diff(c: &Change) -> FileDiff {
    let new_file = matches!(c.status, Status::Added | Status::Untracked);
    let old = (!new_file).then(|| c.old_path.clone().unwrap_or_else(|| c.path.clone()));
    let new = (c.status != Status::Deleted).then(|| c.path.clone());
    let mut f = FileDiff::between_with(old, new, &c.old, &c.new, diff_options());
    f.binary = c.binary;
    f
}

impl State {
    fn load() -> State {
        let mut s = State {
            title: String::new(),
            branch: String::new(),
            summary: String::new(),
            error: None,
            files: TreeModel::new(),
            folder: None,
            diff: DiffState::new(Vec::new()),
            edits: Edits::default(),
            sidebar: PaneState::new(300.0).range(160.0, 600.0),
        };
        s.diff.set_mode(DiffMode::Split);
        s.reload();
        s
    }

    fn reload(&mut self) {
        let snapshot = match repo::snapshot(&repo::dir_from_args()) {
            Ok(snapshot) => snapshot,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        self.error = None;
        self.folder = None;
        self.files =
            FileTree::new().build(snapshot.changes.iter().map(|c| (c.path.as_str(), c.status)));
        self.files.expand_all();
        self.edits.loaded(&snapshot);
        self.diff
            .set_files(snapshot.changes.iter().map(file_diff).collect());
        // Rune goes on editing a file whose text came back the same.
        if let Some(file) = self.diff.editing() {
            let c = &snapshot.changes[file];
            self.edits.opened(&c.path, &c.new);
        }
        self.branch = snapshot.branch;
        self.title = snapshot.name;
        self.count();
    }

    /// Counts the changes for the title bar.
    fn count(&mut self) {
        let (added, removed) = self
            .diff
            .files()
            .iter()
            .fold((0, 0), |(a, r), f| (a + f.additions(), r + f.deletions()));
        self.summary = format!(
            "{}  ·  {} files  +{added} \u{2212}{removed}",
            self.branch,
            self.diff.files().len()
        );
    }

    /// Scrolls to the file at `path`, or to the first one in the folder there.
    fn show_path(&mut self, path: &str, tx: &mut Tx) {
        let inside = |file: &str| file.strip_prefix(path).is_some_and(|r| r.starts_with('/'));
        let first = || self.diff.files().iter().position(|f| inside(f.path()));
        if let Some(file) = self.diff.file_index(path).or_else(first) {
            self.diff.scroll_to_file(file, tx);
        }
    }
}

/// Two rounded buttons, the chosen one raised.
fn modes(s: &State, k: &Kit) -> El {
    let button = |label: &'static str, mode: DiffMode| {
        let on = s.diff.mode() == mode;
        let b = row()
            .key(label)
            .h(24.0)
            .px(12.0)
            .center()
            .radius(5.0)
            .role("radio")
            .label(label)
            .checked(on)
            .on_press(move |s: &mut State, _: &mut Tx| s.diff.set_mode(mode))
            .child(
                text(label)
                    .font(k.ty.ui)
                    .color(hex(if on { TEXT } else { MUTED })),
            );
        if on { b.fill(hex("#2a2a2a")) } else { b }
    };
    row()
        .key("modes")
        .padding(2.0)
        .radius(7.0)
        .fill(hex(BG))
        .role("radiogroup")
        .label("Diff layout")
        .child(button("Unified", DiffMode::Unified))
        .child(button("Split", DiffMode::Split))
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let k = kit();
    let bar = row()
        .key("bar")
        .w_full()
        .h(BAR_H)
        .pl(84.0)
        .pr(10.0)
        .gap(10.0)
        .items_center()
        .fill(hex(PANEL))
        .window_drag()
        .child(
            text(s.title.clone())
                .font(theme::strong(&k))
                .color(k.c.text_base),
        )
        .child(text(s.summary.clone()).font(k.ty.ui).color(k.c.text_muted))
        .child(row().grow(1.0))
        .child(modes(s, &k));

    let message = s.error.clone().or_else(|| {
        s.diff
            .files()
            .is_empty()
            .then(|| "No changes in the working tree.".to_owned())
    });
    let main = match message {
        Some(m) => col()
            .w_full()
            .h_full()
            .padding(48.0)
            .child(text(m).font(k.ty.ui).color(k.c.text_muted)),
        None => changes::changes(s, &k),
    };
    let body = SplitView::new(main)
        .sidebar(
            &s.sidebar,
            |s: &mut State| &mut s.sidebar,
            sidebar::sidebar(s, &k),
        )
        .titlebar(false)
        .hide_sidebar_toggle()
        .flat_main(true)
        .build(&k)
        .grow(1.0)
        .min_h(0.0);
    col()
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .child(bar)
        .child(body)
        .children(edit::dialog(s, &k))
}

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.edits.ask.is_some() {
        return false;
    }
    if ev.is_command('r') {
        s.leave(Then::Reload, tx);
        return true;
    }
    if ev.is_command('s') {
        s.save(&[], None, tx);
        return true;
    }
    if ev.is_command('e') {
        let file = s.diff.editing().unwrap_or(s.diff.visible_file());
        s.toggle_edit(file, tx);
        return true;
    }
    s.diff.key(ev, tx)
}

fn main() {
    let spec = AppSpec {
        scenes: &[("unified", |s: &mut State| {
            s.diff.set_mode(DiffMode::Unified)
        })],
        on_key: Some(on_key),
        families: (".SF NS", "JetBrainsMono Nerd Font, ui-monospace"),
        ..AppSpec::new("Viewer (Rune)", (1440.0, 900.0), State::load, view)
    };
    let chrome = Chrome {
        full_size_content: true,
        traffic_lights: Some((14.0, 12.0)),
        drag_regions: true,
    };
    App::new(spec)
        .chrome(chrome)
        .on_quit_request(|s, _| {
            if s.edits.unsaved().next().is_none() {
                return QuitResponse::Quit;
            }
            s.edits.ask = Some(edit::Ask::Unsaved(Then::Quit));
            QuitResponse::Defer
        })
        .run();
}
