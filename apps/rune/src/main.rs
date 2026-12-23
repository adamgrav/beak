//! The repository's files and changes in `rune-kit`'s tree, editor and diff, dressed in Pierre's
//! dark palette.
mod buffers;
mod changes;
mod commands;
mod edit;
mod find;
mod graph;
mod icons;
mod lang;
mod markdown;
mod palette;
mod replace;
mod search;
mod sidebar;
mod source;
mod sync;
mod theme;
mod work;

use std::collections::BTreeMap;
use std::rc::Rc;

use repo::{Snapshot, Status};
use rune::{App, AppSpec, Chrome, Cursor, Cx, El, Latest, QuitResponse, Tx, col, icon, row, text};
use rune_kit::diff::{DiffMode, DiffState, FileDiff};
use rune_kit::{FileNode, Kit, PaneState, SplitView, TreeModel};

use buffers::Buffers;
use edit::{Edits, Then};
use find::Find;
use graph::Graph;
use lang::Colors;
use markdown::{Images, is_markdown};
use palette::Palette;
use search::Search;
use source::{Shown, Source};
use theme::{BG, MUTED, PANEL, TEXT, hex, kit};
use work::Worker;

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
    summary: String,
    error: Option<String>,
    /// The changes were not read yet.
    loading: bool,
    worker: Option<Worker>,
    /// How many things the worker was asked to do and has not finished.
    running: usize,
    /// Quit as soon as nothing is running: a file must not be left half replaced.
    quitting: bool,
    screen: Screen,
    /// Every file, for the Files screen.
    explorer: TreeModel<FileNode<()>>,
    paths: Vec<String>,
    statuses: Rc<BTreeMap<String, Status>>,
    buffers: Buffers,
    images: Rc<Images>,
    find: Find,
    search: Search,
    palette: Option<Palette>,
    /// The diff no longer shows the files as they are.
    stale: bool,
    snapshot: Snapshot,
    /// The diff of each change in `snapshot`, without unsaved text.
    diffs: Vec<FileDiff>,
    source: Source,
    graph: Graph,
    /// The commit that the diff shows in place of the changes.
    commit: Option<Shown>,
    commit_request: Latest<Result<Shown, String>>,
    /// Which commit, side and path each file of the diff is of.
    shown: Vec<(Option<String>, bool, String)>,
    diff: DiffState,
    colors: Rc<Colors>,
    edits: Edits,
    sidebar: PaneState,
}

impl State {
    fn load() -> State {
        let mut s = State {
            title: String::new(),
            summary: String::new(),
            error: None,
            loading: true,
            worker: None,
            running: 0,
            quitting: false,
            screen: Screen::Files,
            explorer: TreeModel::new(),
            paths: Vec::new(),
            statuses: Rc::default(),
            buffers: Buffers::default(),
            images: Rc::default(),
            find: Find::default(),
            search: Search::default(),
            palette: None,
            stale: false,
            snapshot: Snapshot::default(),
            diffs: Vec::new(),
            source: Source::default(),
            graph: Graph::default(),
            commit: None,
            commit_request: Latest::default(),
            shown: Vec::new(),
            diff: DiffState::new(Vec::new()),
            colors: Rc::new(Colors::new(&[])),
            edits: Edits::default(),
            sidebar: PaneState::new(300.0).range(160.0, 600.0),
        };
        s.diff.set_mode(DiffMode::Split);
        match repo::open(&repo::dir_from_args()) {
            Ok((root, git)) => {
                s.title = repo::name(&root);
                s.edits.root = root;
                s.edits.git = git;
                match repo::files(&s.edits.root, git) {
                    Ok(files) => s.list_files(files),
                    Err(e) => s.error = Some(e.to_string()),
                }
            }
            Err(e) => s.error = Some(e.to_string()),
        }
        s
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

    /// Quits once nothing is running, unless that has led to a question.
    fn quit(&mut self, tx: &mut Tx) {
        self.quitting = self.edits.ask.is_none();
        if self.quitting && self.running == 0 {
            tx.quit();
        }
    }

    /// Without a watcher, nothing else would say that the files changed.
    fn after_save(&mut self) {
        if let Some(worker) = &self.worker {
            worker.saved();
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
                self.fill_diff();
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
}

fn modes(s: &State, k: &Kit) -> El {
    let split = s.diff.mode() == DiffMode::Split;
    let set = |mode| move |s: &mut State, _: &mut Tx| s.diff.set_mode(mode);
    switch("Diff layout")
        .child(choice("Unified", !split, k, set(DiffMode::Unified)))
        .child(choice("Split", split, k, set(DiffMode::Split)))
}

/// A row for some rounded buttons, the chosen one raised.
fn switch(label: &'static str) -> El {
    row()
        .key("modes")
        .padding(2.0)
        .radius(7.0)
        .shrink_by(0.0)
        .fill(hex(BG))
        .role("radiogroup")
        .label(label)
}

fn choice(
    label: &'static str,
    on: bool,
    k: &Kit,
    choose: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let b = row()
        .key(label)
        .h(24.0)
        .px(12.0)
        .center()
        .radius(5.0)
        .role("radio")
        .label(label)
        .checked(on)
        .on_press(choose)
        .child(
            text(label)
                .font(k.ty.ui)
                .color(hex(if on { TEXT } else { MUTED })),
        );
    if on { b.fill(hex("#2a2a2a")) } else { b }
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
        (_, Some(b)) => bar
            .child(
                text(b.path.clone())
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .truncate_head()
                    .shrink(),
            )
            .children(is_markdown(&b.path).then(|| {
                let show = |on| move |s: &mut State, tx: &mut Tx| s.preview(on, tx);
                switch("Markdown")
                    .child(choice("Source", !b.rendered, &k, show(false)))
                    .child(choice("Preview", b.rendered, &k, show(true)))
            })),
        _ => bar,
    };

    let message = s.error.clone().or_else(|| {
        (s.screen == Screen::Changes && s.diff.files().is_empty()).then(|| {
            let none = if s.loading {
                "Reading the changes\u{2026}"
            } else if s.edits.git {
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
        None => col()
            .w_full()
            .h_full()
            .children(source::commit_bar(s, &k))
            .child(
                col()
                    .key("diff")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(changes::changes(s, &k)),
            ),
    };
    let body = SplitView::new(main)
        .sidebar(
            &s.sidebar,
            |s: &mut State| &mut s.sidebar,
            match s.screen {
                Screen::Files => sidebar::explorer(s, &k),
                Screen::Search => search::sidebar(s, &k),
                Screen::Changes => source::sidebar(s, &k),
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
        setup: Some(State::start),
        poll: Some(|s: &mut State, _, tx: &mut Tx| {
            let any = s.poll();
            if any && s.quitting {
                s.quit(tx);
            }
            any
        }),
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
                s.quitting = s.running > 0;
                return if s.quitting {
                    QuitResponse::Defer
                } else {
                    QuitResponse::Quit
                };
            }
            s.edits.ask = Some(edit::Ask::Unsaved(unsaved, Then::Quit));
            QuitResponse::Defer
        })
        .run();
}
