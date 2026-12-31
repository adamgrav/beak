//! The repository's files and changes in `rune-kit`'s tree, editor and diff, dressed in Pierre's
//! dark palette.
mod blocks;
mod buffers;
mod busy;
mod carets;
mod cells;
mod changes;
mod commands;
mod comment;
mod compare;
mod conflicts;
mod diff_find;
mod diff_tabs;
mod edit;
mod entries;
mod files;
mod find;
mod fonts;
mod graph;
mod gutter;
mod history;
mod icons;
mod ignored;
mod install;
mod kept;
mod lang;
mod live;
mod markdown;
mod outline;
mod pages;
mod palette;
mod panes;
mod pictures;
mod pill;
mod prose;
mod replace;
mod review;
mod reviewed;
mod search;
mod settings;
mod sidebar;
#[cfg(test)]
mod simulate;
mod source;
mod start;
mod sync;
mod table;
mod tabs;
mod terminal;
mod theme;
mod update;
mod windows;
mod work;
mod worktrees;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use repo::{Snapshot, Status};
use rune::{
    App, AppHandle, AppSpec, Chrome, CloseResponse, Cursor, Cx, El, Latest, QuitResponse, Tx,
    Waker, col, icon, row, text,
};
use rune_kit::diff::{DiffMode, DiffState, FileDiff};
use rune_kit::{FileNode, Kit, PaneState, SplitView, TreeModel};

use buffers::As;
use buffers::Buffers;
use diff_find::DiffFind;
use diff_tabs::{Opening, View, Walk};
use edit::{Edits, Then};
use find::Find;
use graph::Graph;
use ignored::Ignored;
use kept::{Found, Kept};
use lang::Colors;
use markdown::{Images, is_markdown};
use palette::Palette;
use search::Search;
use source::{Shown, Source, Wish};
use start::Start;
use terminal::Terminals;
use theme::{BG, MUTED, PANEL, TEXT, hex, kit};
use work::Worker;

const BAR_H: f32 = 40.0;
const RAIL_W: f32 = 44.0;

/// Leave room for the editor even at high zoom. Only constrain the rendered
/// copy so resizing the window back recovers the user's preferred width.
fn sidebar_for(sidebar: PaneState, width: f32) -> PaneState {
    const ROOM: f32 = 96.0;
    let limit = (width - RAIL_W - ROOM).clamp(1.0, sidebar.max_width());
    sidebar
        .with_width(sidebar.width())
        .range(sidebar.min_width().min(limit), limit)
}

#[test]
fn the_sidebar_leaves_room_for_the_editor_at_double_zoom() {
    let saved = PaneState::new(300.0).range(160.0, 600.0);
    assert_eq!(sidebar_for(saved, 320.0).shown_width(), 180.0);
    assert_eq!(sidebar_for(saved, 640.0).shown_width(), 300.0);
    assert_eq!(sidebar_for(saved.collapsed(), 320.0).shown_width(), 0.0);
}
/// How much something shrinks that gives way only when nothing else in its row can.
const LAST: f32 = 0.001;
/// How small a window can be made.
const LEAST: (f32, f32) = (640.0, 400.0);

/// What stands beside the open files.
#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Files,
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
    /// Why the changes could not be read when they were last.
    trouble: Option<String>,
    busy: busy::Busy,
    /// What to do as soon as nothing is running: a file must not be left half replaced.
    leaving: Option<Then>,
    waker: Option<Waker>,
    /// The title that the window was given last.
    titled: String,
    screen: Screen,
    /// Every file, for the Files screen.
    explorer: TreeModel<FileNode<()>>,
    paths: Vec<String>,
    /// Folders to show as well, though they may hold none of these files.
    folders: Vec<String>,
    /// What Git ignores, to show as well.
    ignored: Rc<Ignored>,
    /// The folder chosen in a row of the tree that shows several as one.
    part: Option<String>,
    /// The one that is being given another name there.
    renamed_part: Option<String>,
    /// The folder that what is being dragged would go to.
    landing: Option<String>,
    statuses: Rc<BTreeMap<String, Status>>,
    /// The tabs that are in use: with the editor split, those of one side.
    buffers: Buffers,
    /// The other side.
    beside: Option<Buffers>,
    /// Whether the side in use is the right one.
    right: bool,
    /// The part of the width that the left side takes.
    share: f32,
    /// Where the tab that is being dragged would go.
    spot: Option<panes::Spot>,
    copies: markdown::Copies,
    /// The Markdown files of the diff as they read.
    pages: pages::Pages,
    /// The picture that is shown large.
    enlarged: Option<(rune::image::Image, String)>,
    zoom: rune_kit::ImageZoom,
    images: Rc<Images>,
    find: Find,
    /// The change in the open file whose old text shows.
    peek: Option<gutter::Peek>,
    search: Search,
    palette: Option<Palette>,
    /// The diff no longer shows the files as they are.
    stale: bool,
    snapshot: Snapshot,
    /// The diff of each change in `snapshot`, without unsaved text.
    diffs: Rc<Vec<FileDiff>>,
    source: Source,
    graph: Graph,
    /// The commits of one file, in place of all.
    history: Option<history::History>,
    /// Current path to its name in HEAD for moves made in this window.
    history_moves: BTreeMap<String, String>,
    history_request: Latest<Result<history::History, String>>,
    pending_history: Option<history::Pending>,
    blame: history::Blames,
    /// Whether the headings of Markdown files are listed beside them.
    outline: bool,
    review: review::Review,
    reviewed: reviewed::Reviewed,
    /// The commit whose files are listed.
    commit: Option<Rc<Shown>>,
    commit_request: Latest<Result<source::Read, String>>,
    /// All work since the branch parted from another one.
    comparison: Option<Rc<Shown>>,
    /// The branch that this is to be, once that is known.
    compared_with: Option<repo::git::Branch>,
    compare_request: Latest<Result<compare::Found, String>>,
    /// What to do with the comparison that was asked for.
    compare_wish: Option<Wish>,
    /// What to do with the commit that was asked for.
    wish: Wish,
    /// A diff to open as soon as that can be done.
    opening: Option<Opening>,
    /// The branches or worktrees to choose from.
    choices: Latest<Result<palette::List, String>>,
    glances: Latest<Vec<(PathBuf, repo::Glance)>>,
    /// The other worktrees that this window showed, as they were left.
    aside: Vec<Kept>,
    /// How putting the command in its place went.
    installing: Latest<Result<String, String>>,
    /// Reaches the app from outside of its events.
    handle: Rc<OnceCell<AppHandle<State>>>,
    /// The last change in updating that this window shows.
    updates_seen: u64,
    pill: pill::Pill,
    /// Whether the menu offers to restart, and has the daily check ticked.
    menu_shows: (bool, bool),
    /// What the diff shows. It stays filled while another tab is in front.
    view: Option<View>,
    /// The tab that the diff is in, if that shows.
    facing: Option<u32>,
    /// Where each file of the diff is among the changes.
    places: Vec<usize>,
    /// Whether the diff of a single file shows what did not change as well.
    whole: bool,
    walk: Walk,
    /// A file was edited in a tab since the diff was filled.
    retyped: bool,
    /// Which commit, side and path each file of the diff is of.
    shown: Vec<(Option<String>, bool, String)>,
    /// The blocks of each file of the diff.
    blocks: Vec<Vec<blocks::Block>>,
    diff: DiffState,
    caret: carets::Rest,
    colors: Rc<Colors>,
    edits: Edits,
    sidebar: PaneState,
    terminals: Terminals,
    diff_find: DiffFind,
    start_page: Start,
    keeper: kept::Keeper,
    /// What this window is called among all.
    key: String,
    place: windows::Place,
    /// To close as soon as the small windows gave back what is not saved in them.
    closing: bool,
    /// The arrow keys are going through the tree.
    stepping: bool,
}

impl State {
    /// Without a folder, the window starts empty.
    fn load(key: String, folder: Option<&Path>) -> State {
        let mut s = State {
            title: String::new(),
            summary: String::new(),
            error: None,
            loading: folder.is_some(),
            worker: None,
            trouble: None,
            busy: busy::Busy::default(),
            leaving: None,
            waker: None,
            titled: String::new(),
            screen: Screen::Files,
            explorer: TreeModel::new(),
            paths: Vec::new(),
            folders: Vec::new(),
            ignored: Rc::default(),
            part: None,
            renamed_part: None,
            landing: None,
            statuses: Rc::default(),
            buffers: Buffers::default(),
            beside: None,
            right: false,
            share: 0.5,
            spot: None,
            copies: markdown::Copies::default(),
            pages: pages::Pages::default(),
            enlarged: None,
            zoom: rune_kit::ImageZoom::new(),
            images: Rc::default(),
            find: Find::default(),
            peek: None,
            search: Search::default(),
            palette: None,
            stale: false,
            snapshot: Snapshot::default(),
            diffs: Rc::default(),
            source: Source::default(),
            graph: Graph::default(),
            history: None,
            history_moves: BTreeMap::new(),
            history_request: Latest::default(),
            pending_history: None,
            blame: history::Blames::default(),
            outline: false,
            review: review::Review::default(),
            reviewed: reviewed::Reviewed::default(),
            commit: None,
            commit_request: Latest::default(),
            comparison: None,
            compared_with: None,
            compare_request: Latest::default(),
            compare_wish: None,
            wish: Wish::default(),
            opening: None,
            choices: Latest::default(),
            glances: Latest::default(),
            aside: Vec::new(),
            installing: Latest::default(),
            handle: Rc::default(),
            updates_seen: 0,
            pill: pill::Pill::default(),
            menu_shows: commands::menu_shows(),
            view: None,
            facing: None,
            places: Vec::new(),
            whole: true,
            walk: Walk::default(),
            retyped: false,
            shown: Vec::new(),
            blocks: Vec::new(),
            diff: DiffState::new(Vec::new()),
            caret: carets::Rest::default(),
            colors: Rc::new(Colors::new(Rc::default())),
            edits: Edits::default(),
            sidebar: PaneState::new(300.0).range(160.0, 600.0),
            terminals: Terminals::default(),
            diff_find: DiffFind::default(),
            start_page: Start::default(),
            keeper: kept::Keeper::default(),
            key,
            place: windows::Place::new(),
            closing: false,
            stepping: false,
        };
        s.diff.set_mode(DiffMode::Split);
        let Some(folder) = folder else {
            s.start_page.focus();
            return s;
        };
        match repo::env::hastily(|| repo::open(folder)) {
            Ok((root, git)) => {
                start::opened(&root);
                s.title = repo::name(&root);
                s.edits.root = root;
                s.edits.git = git;
                if git {
                    s.review.read(&s.edits.root);
                    s.reviewed.read(&s.edits.root);
                }
                match repo::env::hastily(|| repo::list(&s.edits.root, git)) {
                    Ok(listing) => {
                        s.folders = listing.folders;
                        s.hold_ignored(listing.ignored);
                        s.list_files(listing.files);
                    }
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

    /// What the window is called in the menu and in Mission Control.
    fn window_title(&self) -> String {
        let open = self.buffers.current().filter(|_| self.is_small());
        open.map_or_else(
            || self.title.clone(),
            |b| {
                let path = b.title();
                let name = path.rsplit('/').next().unwrap_or(&path);
                format!("{name} \u{2014} {}", self.title)
            },
        )
    }

    /// Gives up what the window shows once nothing is running, unless that has led to a question.
    fn give_up(&mut self, then: Then, tx: &mut Tx) {
        if self.edits.ask.is_some() {
            self.leaving = None;
            tx.cancel_quit();
        } else if self.busy.any() {
            self.leaving = Some(then);
        } else {
            self.leaving = None;
            // Editing can continue while we wait for Git. A new quit request
            // checks its journal, but closing or switching drops the buffers.
            if matches!(
                then,
                Then::CloseWindow | Then::Folder(_) | Then::Worktree(_)
            ) && self.ask_again(&[], &then)
            {
                return;
            }
            match then {
                // Asks the other windows too.
                Then::Quit => tx.request_quit(),
                Then::CloseWindow if self.leave_note() => tx.close_window(),
                Then::Folder(folder) => self.change_folder(&folder, tx),
                Then::Worktree(folder) => self.change_worktree(&folder, tx),
                _ => {}
            }
        }
    }

    /// Says goodbye, as the window is gone.
    fn closed(&mut self) {
        windows::closed(&self.key);
        // Those that close as the app quits come back.
        if !rune::quitting() {
            self.keep_note();
            self.close_small();
            self.keep_no_more();
        }
    }

    /// Without a watcher, nothing else would say that the files changed.
    fn after_save(&mut self) {
        if let Some(worker) = &self.worker {
            worker.saved();
        }
    }

    /// Changes what stands beside the editor.
    fn show(&mut self, screen: Screen, _: &mut Tx) {
        if self.screen == screen {
            return;
        }
        self.screen = screen;
        self.look();
        if screen == Screen::Search {
            self.start_search();
        }
    }
}

impl State {
    /// Starts with all changes on one page.
    fn show_all(&mut self) {
        self.screen = Screen::Changes;
        self.opening = Some(Opening {
            view: View::all(None),
            keep: true,
            line: None,
        });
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
        .key(label)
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
    let button = |screen: Screen, label: &'static str, keys, glyph| {
        let on = s.screen == screen && s.sidebar.is_open();
        let b = row()
            .key(label)
            .w(32.0)
            .h(32.0)
            .center()
            .radius(6.0)
            .role("tab")
            .label(label)
            .help(format!("{label}   {}", commands::symbols(keys)))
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
    let mut changes = button(Screen::Changes, "Changes", "ctrl+shift+g", &icons::CHANGES);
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
        .child(button(Screen::Files, "Files", "mod+shift+e", &icons::FILES))
        .child(button(
            Screen::Search,
            "Search",
            "mod+shift+f",
            &icons::SEARCH,
        ))
        .child(changes)
}

/// What is below the title bar: `main`, with the sidebar beside it unless there is nothing yet.
fn body(s: &State, main: El, k: &Kit, sidebar: PaneState) -> El {
    // What is left below the bar, however high that is.
    let place = row().key("body").w_full().grow(1.0).min_h(0.0);
    if s.is_blank() || s.is_small() {
        return place.child(main);
    }
    let body = SplitView::new(main)
        .sidebar(
            &sidebar,
            |s: &mut State| &mut s.sidebar,
            match s.screen {
                Screen::Files => sidebar::explorer(s, k),
                Screen::Search => search::sidebar(s, k),
                Screen::Changes => source::sidebar(s, k),
            },
        )
        .titlebar(false)
        .hide_sidebar_toggle()
        .flat_main(true)
        .build(k)
        .grow(1.0)
        .min_w(0.0);
    place.child(rail(s, k)).child(body)
}

/// The branch that is checked out, to choose another one.
fn branch(s: &State, k: &Kit) -> Option<El> {
    let name = &s.snapshot.branch;
    (s.edits.git && !name.is_empty()).then(|| {
        row()
            .key("branch")
            .shrink()
            // The icon stays.
            .min_w(30.0)
            .h(24.0)
            .px(6.0)
            .gap(4.0)
            .items_center()
            .radius(5.0)
            .hover(hex("#262626"))
            .cursor(Cursor::Pointer)
            .label(format!("Branch {name}"))
            .on_press(|s: &mut State, _: &mut Tx| s.choose_branch())
            .child(
                row()
                    .shrink_by(0.0)
                    .child(icon(&icons::CHANGES, 14.0).color(hex(MUTED))),
            )
            .child(
                text(name.clone())
                    .font(k.ty.ui)
                    .color(hex(MUTED))
                    .truncate()
                    .shrink(),
            )
    })
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = kit();
    let zoom = settings::zoom();
    cx.zoom(zoom);
    s.keep_soon();
    let bar = row()
        .key("bar")
        .w_full()
        .h(BAR_H)
        // Past the buttons of the window, which stay as large as they are.
        .pl(84.0 / zoom.min(1.0))
        .pr(10.0)
        .gap(10.0)
        .items_center()
        .fill(hex(PANEL))
        .window_drag()
        .child(
            text(s.title.clone())
                .font(theme::strong(&k))
                .color(k.c.text_base)
                .truncate()
                .min_w(0.0)
                .shrink_by(LAST),
        )
        .children(branch(s, &k))
        .children(s.is_small().then(|| {
            let label = "Move Back to Main Window".to_owned();
            source::action(label, &icons::UNDO, State::return_tabs)
        }))
        .children((!s.is_small()).then(|| {
            text(s.summary.clone())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .truncate()
                .shrink()
        }))
        .children(busy::view(s, &k))
        .children(terminal::bell(s, &k))
        .child(row().grow(1.0))
        .children(update::button(&k).filter(|_| !s.is_small() && !s.pill.open));
    let bar = match s.buffers.current() {
        Some(b) if b.diff.is_some() => bar
            .children(s.has_pages().then(|| {
                let show = |on| move |s: &mut State, _: &mut Tx| s.show_pages(on);
                switch("Markdown")
                    .child(choice("Source", !s.pages.on, &k, show(false)))
                    .child(choice("Page", s.pages.on, &k, show(true)))
            }))
            .children((!s.diff.files().is_empty()).then(|| modes(s, &k))),
        Some(b) => bar
            .child(
                text(files::shown(&b.path).to_owned())
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .truncate_head()
                    .shrink(),
            )
            .children(is_markdown(&b.path).then(|| outline::button(s)))
            .children(is_markdown(&b.path).then(|| {
                let show = |as_| move |s: &mut State, tx: &mut Tx| s.show_as(as_, tx);
                switch("Markdown")
                    .child(choice(
                        "Source",
                        b.shown == As::Source,
                        &k,
                        show(As::Source),
                    ))
                    .child(choice("Page", b.shown == As::Page, &k, show(As::Page)))
            })),
        None => bar,
    };

    let (width, height) = cx.window_size();
    let sidebar = sidebar_for(s.sidebar, width);
    let panel_h = s.terminals.shown_height(height - BAR_H);
    let side = if s.is_small() {
        0.0
    } else {
        RAIL_W + sidebar.shown_width()
    };
    let main = match s.error.clone() {
        _ if s.is_blank() => start::view(s, &k),
        Some(m) => col()
            .w_full()
            .h_full()
            .padding(48.0)
            .center()
            .child(text(m).font(k.ty.ui).color(k.c.text_muted).wrap()),
        None => panes::view(
            s,
            [width - side, height - BAR_H - panel_h],
            &k,
            cx.env().scale,
        ),
    };
    let main = col()
        .w_full()
        .h_full()
        .child(col().key("main").w_full().grow(1.0).min_h(0.0).child(main))
        .children(s.terminals.open.then(|| terminal::panel(s, panel_h, &k)));
    col()
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .on_paste(|s: &mut State, text, _| s.paste_in_terminal(text))
        .child(bar)
        .child(body(s, main, &k, sidebar))
        // Of the window and of nothing in it, for no screen to push it out.
        .children(pill::view(s, width, panel_h, &k))
        .children(palette::view(s, &k))
        .children(edit::dialog(s, &k))
        .children(markdown::enlarged(s, [width, height], &k))
}

/// The window `key` on `folder`, or an empty one. With `kept`, it is as it was then.
fn app(key: String, folder: Option<PathBuf>, kept: Option<Kept>) -> App<State> {
    let spec = AppSpec {
        scenes: &[
            ("unified", |s: &mut State| {
                s.diff.set_mode(DiffMode::Unified);
                s.show_all();
            }),
            ("changes", State::show_all),
        ],
        on_key: Some(commands::on_key),
        setup: Some(|s: &mut State, waker| {
            s.start(waker);
            s.tell_wrong_settings();
            for found in OTHERS.take() {
                open_as(found.kept.folder(), |key| Some(found.claim(key)));
            }
            s.tell_failed_update();
            s.tell_updated();
        }),
        poll: Some(|s: &mut State, now, tx: &mut Tx| {
            let gliding = s.zoom.poll(now, tx);
            let any = gliding | s.poll() | s.poll_terminals(tx) | s.poll_windows(tx);
            let any = any | s.poll_updates(tx) | s.poll_pill(tx) | s.poll_busy(tx);
            s.stepping = false;
            if let Some(y) = s.source.graph_to.take() {
                tx.scroll_to_instant("graph", 0.0, y);
            }
            s.face_diff(tx);
            s.poll_keeper(tx);
            let any = any | s.poll_blame() | s.caret.poll(tx);
            if any && let Some(then) = s.leaving.take() {
                s.give_up(then, tx);
            }
            let title = s.window_title();
            if s.titled != title {
                s.titled.clone_from(&title);
                tx.set_title(title);
            }
            any
        }),
        families: settings::families(),
        min_size: Some(LEAST),
        ..AppSpec::without_init("Beak", (1440.0, 900.0), view)
    };
    let chrome = Chrome {
        full_size_content: true,
        traffic_lights: Some((14.0, 12.0)),
        drag_regions: true,
    };
    let placement = kept.as_ref().and_then(Kept::placement);
    let handle = Rc::new(OnceCell::new());
    let own = handle.clone();
    let app = App::new_with(spec, move || {
        let mut s = State::load(key.clone(), folder.as_deref());
        s.handle = own.clone();
        if let Some(kept) = kept.clone() {
            s.bring_back(kept);
        }
        s
    });
    let _ = handle.set(app.handle());
    let app = match placement {
        Some(placement) => app.window_placement(placement),
        None => app,
    };
    commands::menu_items()
        .fold(app, App::menu_item)
        .chrome(chrome)
        .on_ime(|s, ime, _| s.terminal_ime(ime))
        .on_focus(|s, on, _| {
            s.terminals.window_focused(on);
            if on {
                windows::focused(&s.key);
                s.used();
                s.look_outside();
                s.read_notes();
                s.refresh_start();
                s.check_daily();
            }
        })
        .on_key_capture(|s, ev, tx| s.tree_key(ev, tx) || s.caret_key(ev, tx))
        .on_window_event(|s, ev, tx| {
            s.caret.saw(ev);
            if let rune::WindowEvent::ModifiersChanged(mods) = ev
                && s.terminals.held(mods.cmd)
            {
                // Links are looked for then.
                tx.wake_after(std::time::Duration::ZERO);
            }
            false
        })
        .on_open_files(State::open_from_outside)
        .on_placement(|s, placement, _| {
            s.moved(placement);
            false
        })
        .on_close(|s, _| s.closed())
        .on_close_request(|s, tx| {
            s.close_window(tx);
            CloseResponse::Defer
        })
        .on_quit_request_with_reason(|s, why, tx| {
            s.finish_return(tx);
            let unsaved: Vec<String> = s.edits.unsaved().map(str::to_owned).collect();
            let kept = s.keep(true);
            // What a restart would end was said before it.
            let asks = !why.is_session_end() && !why.is_update();
            if asks && s.asks_to_end(&Then::Quit) {
                // Nothing is to be thrown away before that is settled.
            } else if !kept && !s.leave_note() {
                // A failed note write is still being edited in this window.
            } else if !unsaved.is_empty() && !kept {
                s.edits.ask = Some(edit::Ask::Unsaved(unsaved, Then::Quit));
            } else if s.busy.any() {
                s.leaving = Some(Then::Quit);
            } else {
                return QuitResponse::Quit;
            }
            if s.edits.ask.is_some()
                && let Some(key) = tx.window_key().map(str::to_owned)
            {
                tx.focus_window(key);
            }
            QuitResponse::Defer
        })
}

fn open_window(folder: Option<PathBuf>) {
    open_as(folder, |_| None);
}

/// Opens another window, as `kept` says when told what it is called.
fn open_as(folder: Option<PathBuf>, kept: impl FnOnce(&str) -> Option<Kept>) {
    thread_local!(static OPENED: Cell<usize> = const { Cell::new(0) });
    let n = OPENED.get() + 1;
    OPENED.set(n);
    let key = format!("window-{n}");
    let kept = kept(&key);
    // What is to open meanwhile may be for this one.
    let root = folder.clone().unwrap_or_default();
    let place = kept.as_ref().map(|k| k.place()).unwrap_or_default();
    windows::shows(&key, place, &root, std::sync::Arc::new(|| {}));
    let app = app(key.clone(), folder, kept);
    #[cfg(test)]
    simulate::opened(key, app);
    #[cfg(not(test))]
    rune::open_window(rune::WindowSpec::from_app(key, app));
}

thread_local! {
    /// The windows of the last run that are still to be opened.
    static OTHERS: RefCell<Vec<Found>> = const { RefCell::new(Vec::new()) };
}

fn main() {
    update::replace_if_asked();
    let exe = std::env::current_exe().unwrap_or_default();
    let folder = if exe
        .parent()
        .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
    {
        repo::env::adopt(terminal::users_shell());
        // What to open comes as an event.
        None
    } else {
        repo::dir_from_args()
    };
    let (mut found, lost): (Vec<_>, Vec<_>) = kept::begin().into_iter().partition(Found::is_useful);
    lost.into_iter().for_each(Found::forget);
    kept::sort(&mut found);
    let first = match &folder {
        Some(_) if !found.iter().any(|f| !f.kept.is_small()) => None,
        Some(folder) => {
            let root = repo::env::hastily(|| repo::open(folder));
            let root = root.map(|(root, _)| root).ok();
            found
                .iter()
                .position(|f| Some(&f.kept.root) == root.as_ref() && !f.kept.is_small())
        }
        // The one used last.
        None => found.iter().rposition(|f| !f.kept.is_small()),
    };
    let first = first.map(|i| found.remove(i).claim("main"));
    OTHERS.set(found);
    let folder = folder.or_else(|| first.as_ref()?.folder());
    app("main".to_owned(), folder, first).run();
}
