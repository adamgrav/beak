//! The repository's files and changes in `rune-kit`'s tree, editor and diff, dressed in Pierre's
//! dark palette.
mod buffers;
mod changes;
mod commands;
mod edit;
mod find;
mod icons;
mod lang;
mod palette;
mod search;
mod sidebar;
mod theme;

use std::collections::BTreeMap;
use std::rc::Rc;

use repo::{Change, Status};
use rune::{App, AppSpec, Chrome, Cursor, Cx, El, QuitResponse, Tx, col, icon, row, text};
use rune_kit::diff::{DiffMode, DiffOptions, DiffState, FileDiff};
use rune_kit::{FileNode, FileTree, Kit, PaneState, SplitView, TreeModel};

use buffers::Buffers;
use edit::{Edits, Then};
use find::Find;
use lang::Colors;
use palette::Palette;
use search::Search;
use theme::{BG, MUTED, PANEL, TEXT, hex, kit};

const BAR_H: f32 = 40.0;
const RAIL_W: f32 = 44.0;

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Files,
    /// The open files as well, with a search of all files beside them.
    Search,
    Changes,
}

struct State {
    title: String,
    branch: String,
    summary: String,
    error: Option<String>,
    screen: Screen,
    /// Every file, for the Files screen.
    explorer: TreeModel<FileNode<()>>,
    paths: Vec<String>,
    statuses: Rc<BTreeMap<String, Status>>,
    buffers: Buffers,
    find: Find,
    search: Search,
    palette: Option<Palette>,
    /// The diff no longer shows the files as they are.
    stale: bool,
    files: TreeModel<FileNode<Status>>,
    /// The folder chosen in a row that shows several as one.
    folder: Option<String>,
    diff: DiffState,
    colors: Rc<Colors>,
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
            screen: Screen::Files,
            explorer: TreeModel::new(),
            paths: Vec::new(),
            statuses: Rc::default(),
            buffers: Buffers::default(),
            find: Find::default(),
            search: Search::default(),
            palette: None,
            stale: false,
            files: TreeModel::new(),
            folder: None,
            diff: DiffState::new(Vec::new()),
            colors: Rc::new(Colors::new(std::iter::empty())),
            edits: Edits::default(),
            sidebar: PaneState::new(300.0).range(160.0, 600.0),
        };
        s.diff.set_mode(DiffMode::Split);
        s.reload();
        s
    }

    /// Reads the repository again. What is not saved yet stays, in the diff as well.
    fn reload(&mut self) {
        let mut snapshot = match repo::snapshot(&repo::dir_from_args()) {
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
        self.buffers.refresh(&mut self.edits);
        for c in &mut snapshot.changes {
            if let (None, Some(text)) = (c.locked, self.edits.draft(&c.path)) {
                text.clone_into(&mut c.new);
            }
        }
        self.diff
            .set_files(snapshot.changes.iter().map(file_diff).collect());
        // Rune goes on editing a file whose text came back the same.
        if let Some(file) = self.diff.editing() {
            let c = &snapshot.changes[file];
            self.edits.opened(&c.path, &c.new);
        }
        // An edited file that is no longer a change has no place in the diff.
        let lost: Vec<String> = self.edits.unsaved().map(str::to_owned).collect();
        for path in lost {
            if !self.buffers.has(&path) && self.diff.file_index(&path).is_none() {
                self.buffers.adopt(&path, &self.edits);
            }
        }
        let changes = snapshot.changes.iter();
        self.statuses = Rc::new(changes.map(|c| (c.path.clone(), c.status)).collect());
        let changes = snapshot.changes.into_iter();
        self.colors = Rc::new(Colors::new(changes.map(|c| (c.path, c.old, c.new))));
        self.diff.set_highlight_provider(self.colors.clone());
        self.list_files();
        self.stale = false;
        if self.screen == Screen::Search {
            self.start_search();
        }
        self.branch = snapshot.branch;
        self.title = snapshot.name;
        self.count();
    }

    /// Lists the files again, leaving open folders open.
    fn list_files(&mut self) {
        let paths = match repo::files(&self.edits.root, self.edits.git) {
            Ok(paths) => paths,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        if paths == self.paths {
            return;
        }
        let mut tree = FileTree::new()
            .key("explorer")
            .build(paths.iter().map(|p| (p, ())));
        let mut folders: Vec<&str> = self.explorer.children(None).collect();
        while let Some(id) = folders.pop() {
            if self.explorer.is_expanded(id) {
                tree.set_expanded(id, true);
            }
            folders.extend(self.explorer.children(Some(id)));
        }
        if let Some(b) = self.buffers.current() {
            tree.select(&b.path);
        }
        self.explorer = tree;
        self.paths = paths;
    }

    /// Shows `screen` with the sidebar, or hides the sidebar when it already does.
    fn go_to(&mut self, screen: Screen, tx: &mut Tx) {
        if self.screen == screen {
            self.sidebar.toggle();
        } else if screen == Screen::Search {
            self.open_search(tx);
        } else {
            self.sidebar.set_open(true);
            self.show(screen, tx);
        }
    }

    fn after_save(&mut self) {
        if !self.edits.git {
            return;
        }
        match repo::statuses(&self.edits.root) {
            Ok(statuses) => self.statuses = Rc::new(statuses),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Changes what stands beside the editor, or shows the diff in its place.
    fn show(&mut self, screen: Screen, tx: &mut Tx) {
        if self.screen == screen {
            return;
        }
        let before = std::mem::replace(&mut self.screen, screen);
        if screen == Screen::Changes {
            if self.stale {
                self.reload();
            }
            return;
        }
        if before == Screen::Changes {
            self.diff.stop_edit();
            self.buffers.refresh(&mut self.edits);
            self.buffers.restore_scroll(tx);
        }
        self.look();
        if screen == Screen::Search {
            self.start_search();
        }
    }

    /// Counts the changes for the title bar.
    fn count(&mut self) {
        let (added, removed) = self
            .diff
            .files()
            .iter()
            .fold((0, 0), |(a, r), f| (a + f.additions(), r + f.deletions()));
        let files = self.diff.files().len();
        let noun = if files == 1 { "file" } else { "files" };
        if !self.edits.git {
            self.summary.clear();
            if self.paths.len() == repo::FOLDER_LIMIT {
                self.summary = format!("First {} files", repo::FOLDER_LIMIT);
            }
            return;
        }
        self.summary = format!(
            "{}  ·  {files} {noun}  +{added} \u{2212}{removed}",
            self.branch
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

/// The buttons down the left edge.
fn rail(s: &State, k: &Kit) -> El {
    let button = |screen: Screen, label: &'static str, glyph| {
        let on = s.screen == screen && s.sidebar.is_open();
        let b = row()
            .key(label)
            .w(32.0)
            .h(32.0)
            .center()
            .radius(6.0)
            .role("tab")
            .label(label)
            .a11y_selected(s.screen == screen)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| s.go_to(screen, tx))
            .child(icon(glyph, 20.0).color(hex(if on { TEXT } else { MUTED })));
        if on {
            b.fill(hex(theme::SEPARATOR))
        } else {
            b.hover(hex("#222222"))
        }
    };
    let mut changes = button(Screen::Changes, "Changes", &icons::CHANGES);
    if !s.statuses.is_empty() {
        let count = s.statuses.len();
        let mut font = k.ty.ui;
        font.size = 9.0;
        font.line_height = 12.0;
        font.weight = 600.0;
        changes = changes.child(
            row()
                .pin(None, None, Some(-1.0), Some(-1.0))
                .h(14.0)
                .min_w(14.0)
                .px(3.0)
                .center()
                .radius(7.0)
                .fill(hex(theme::MODIFIED))
                .child(
                    text(if count > 99 {
                        "99+".to_owned()
                    } else {
                        count.to_string()
                    })
                    .font(font)
                    .color(hex(BG)),
                ),
        );
    }
    col()
        .key("rail")
        .w(RAIL_W)
        .h_full()
        .pt(4.0)
        .gap(4.0)
        .items_center()
        .fill(hex(PANEL))
        .role("tablist")
        .label("Views")
        .child(button(Screen::Files, "Files", &icons::FILES))
        .child(button(Screen::Search, "Search", &icons::SEARCH))
        .child(changes)
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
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
        .child(row().grow(1.0));
    let bar = match (s.screen, s.buffers.current()) {
        (Screen::Changes, _) => bar.child(modes(s, &k)),
        (_, Some(b)) => bar.child(
            text(b.path.clone())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .truncate_head()
                .shrink(),
        ),
        _ => bar,
    };

    let message = s.error.clone().or_else(|| {
        (s.screen == Screen::Changes && s.diff.files().is_empty()).then(|| {
            let none = if s.edits.git {
                "No changes in the working tree."
            } else {
                "This folder is not in a Git repository, so there are no changes to show."
            };
            none.to_owned()
        })
    });
    let main = match message {
        Some(m) => col()
            .w_full()
            .h_full()
            .padding(48.0)
            .child(text(m).font(k.ty.ui).color(k.c.text_muted)),
        None if s.screen != Screen::Changes => {
            let (width, height) = cx.window_size();
            let side = RAIL_W + s.sidebar.shown_width();
            buffers::editor(s, [width - side, height - BAR_H], &k)
        }
        None => changes::changes(s, &k),
    };
    let body = SplitView::new(main)
        .sidebar(
            &s.sidebar,
            |s: &mut State| &mut s.sidebar,
            match s.screen {
                Screen::Files => sidebar::explorer(s, &k),
                Screen::Search => search::sidebar(s, &k),
                Screen::Changes => sidebar::sidebar(s, &k),
            },
        )
        .titlebar(false)
        .hide_sidebar_toggle()
        .flat_main(true)
        .build(&k)
        .grow(1.0)
        .min_w(0.0);
    let body = row()
        .key("body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(rail(s, &k))
        .child(body);
    col()
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .child(bar)
        .child(body)
        .children(palette::view(s, &k))
        .children(edit::dialog(s, &k))
}

fn main() {
    let spec = AppSpec {
        scenes: &[
            ("unified", |s: &mut State| {
                s.screen = Screen::Changes;
                s.diff.set_mode(DiffMode::Unified);
            }),
            ("changes", |s: &mut State| s.screen = Screen::Changes),
        ],
        on_key: Some(commands::on_key),
        setup: Some(|s: &mut State, waker| s.search.set_waker(waker)),
        poll: Some(|s: &mut State, _, _: &mut Tx| s.poll_search()),
        families: (".SF NS", "JetBrainsMono Nerd Font, ui-monospace"),
        ..AppSpec::new("Diff Viewer", (1440.0, 900.0), State::load, view)
    };
    let chrome = Chrome {
        full_size_content: true,
        traffic_lights: Some((14.0, 12.0)),
        drag_regions: true,
    };
    let app = commands::menu_items().fold(App::new(spec), App::menu_item);
    app.chrome(chrome)
        .on_quit_request(|s, _| {
            let unsaved: Vec<String> = s.edits.unsaved().map(str::to_owned).collect();
            if unsaved.is_empty() {
                return QuitResponse::Quit;
            }
            s.edits.ask = Some(edit::Ask::Unsaved(unsaved, Then::Quit));
            QuitResponse::Defer
        })
        .run();
}
