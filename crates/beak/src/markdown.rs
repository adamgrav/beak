//! How Markdown reads: its colours and pictures, where its links lead, and the HTML in it.
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use rune::image::Image;
use rune::{El, ElementInfo, ImageCache, TextHit, TextStyle, Tx, col, el, row};
use rune_kit::markdown::{Dialect, InputEdit, InputTransform, MissingImage, Rendered};
use rune_kit::{CopyButton, CopyButtonState, Kit, Markdown, MarkdownStyle, Preview};

use crate::buffers::{As, floor};
use crate::edit::Ask;
use crate::theme::{self, BG, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{State, live};

pub const WIDTH: f32 = 780.0;
/// The lines of a table.
pub const LINE: &str = "#4f4f4f";
/// Between the cells of a table.
pub const RULES: &str = "#343434";
/// The bar beside a quote.
pub const QUOTE: &str = "#5c5c5c";
/// A checkbox's outline and size.
pub const OUTLINE: &str = "#5c5c5c";
pub const BOX: f32 = 16.0;

pub fn is_markdown(path: &str) -> bool {
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    matches!(
        extension.as_deref(),
        Some("md" | "markdown" | "mdown" | "mkd")
    )
}

/// The pictures in the files, read once and again when they change.
#[derive(Default)]
pub struct Images {
    cache: RefCell<Option<ImageCache>>,
    read: RefCell<HashMap<PathBuf, (SystemTime, Image)>>,
    /// Those that were not decoded yet when they were first asked for.
    waiting: RefCell<Vec<Image>>,
    /// Those in the diff, by what is in their files.
    given: RefCell<Vec<(Arc<[u8]>, Image)>>,
}

impl Images {
    pub fn start(&self, waker: rune::Waker) {
        self.cache.replace(Some(ImageCache::new(waker)));
    }

    /// Whether a picture was decoded since this was last asked, so that it can be drawn now.
    pub fn arrived(&self) -> bool {
        let mut waiting = self.waiting.borrow_mut();
        let before = waiting.len();
        waiting.retain(|image| !image.is_ready());
        waiting.len() < before
    }

    /// The picture that a file with these bytes holds.
    pub fn of(&self, bytes: &Arc<[u8]>) -> Option<Image> {
        let mut given = self.given.borrow_mut();
        if let Some((known, image)) = given.iter_mut().find(|g| g.0 == *bytes) {
            // The other may be about to go.
            known.clone_from(bytes);
            return Some(image.clone());
        }
        given.retain(|(bytes, _)| Arc::strong_count(bytes) > 1);
        let image = self.cache.borrow().as_ref()?.load(bytes.clone());
        if !image.is_ready() {
            self.waiting.borrow_mut().push(image.clone());
        }
        given.push((bytes.clone(), image.clone()));
        Some(image)
    }

    pub fn get(&self, path: &Path) -> Option<Image> {
        const LIMIT: u64 = 64 << 20;
        let meta = std::fs::metadata(path).ok()?;
        let time = meta.modified().ok()?;
        if let Some((read, image)) = self.read.borrow().get(path)
            && *read == time
        {
            return Some(image.clone());
        }
        let small = meta.is_file() && meta.len() <= LIMIT;
        let bytes = small.then(|| std::fs::read(path).ok()).flatten()?;
        let image = self.cache.borrow().as_ref()?.load(bytes);
        if !image.is_ready() {
            self.waiting.borrow_mut().push(image.clone());
        }
        let mut read = self.read.borrow_mut();
        read.insert(path.to_owned(), (time, image.clone()));
        Some(image)
    }
}

/// Where a link or picture in the file at `from` leads: a path in the folder that is open, unless
/// it is outside. A file outside may lead anywhere.
fn resolve(from: &str, to: &str) -> Option<String> {
    let to = to.split(['#', '?']).next().unwrap_or_default();
    let to = percent(to);
    let base = Path::new(from).parent().unwrap_or(Path::new(""));
    let joined = match to.strip_prefix('/') {
        Some(from_root) => PathBuf::from(from_root),
        None => base.join(&to),
    };
    let mut out = Vec::new();
    for part in joined.components() {
        match part {
            Component::Normal(part) => out.push(part.to_str()?),
            Component::ParentDir => {
                out.pop()?;
            }
            Component::CurDir => {}
            Component::RootDir if from.starts_with('/') => {}
            _ => return None,
        }
    }
    let root = if joined.is_absolute() { "/" } else { "" };
    Some(format!("{root}{}", out.join("/")))
}

/// `text` with its `%20` and the like read.
pub fn percent(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.as_bytes().iter();
    while let Some(&b) = bytes.next() {
        let hex = bytes.as_slice().get(..2).filter(|_| b == b'%');
        let hex = hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        if hex.is_some() {
            bytes.nth(1);
        }
        out.push(hex.unwrap_or(b));
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// The scheme that `link` names, if any, such as `https:`.
fn scheme(link: &str) -> Option<&str> {
    let (scheme, _) = link.split_once(':')?;
    let ok = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    (!scheme.is_empty() && scheme.chars().all(ok)).then_some(scheme)
}

/// Goes through the lines of `text` outside fenced code, with where each starts.
fn prose_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut fence: Option<(char, usize)> = None;
    let mut at = 0;
    text.split_inclusive('\n').filter_map(move |line| {
        let start = at;
        at += line.len();
        let bare = line.trim_start();
        let mark = bare.chars().next().filter(|c| "`~".contains(*c));
        let run = mark.map_or(0, |c| bare.len() - bare.trim_start_matches(c).len());
        match fence {
            Some((c, n)) => {
                if mark == Some(c) && run >= n && bare[run..].trim().is_empty() {
                    fence = None;
                }
                None
            }
            None if run >= 3 && !(mark == Some('`') && bare[run..].contains('`')) => {
                fence = mark.map(|c| (c, run));
                None
            }
            None => Some((start, line)),
        }
    })
}

/// The name that a link to the heading `text` uses, as GitHub makes it.
fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c == ']' && chars.peek() == Some(&'(') {
            // Where a link leads is no part of its text.
            chars.by_ref().find(|c| *c == ')');
        } else if c == ' ' {
            out.push('-');
        } else if c.is_alphanumeric() || c == '-' || c == '_' {
            out.extend(c.to_lowercase());
        }
    }
    out
}

pub struct Heading {
    /// Where it starts.
    pub at: usize,
    /// From 1 to 6.
    pub level: usize,
    pub title: String,
    /// The name that links to it use.
    slug: String,
}

/// What `text` reads as without the marks for bold, code and links.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut code = false;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' => code = !code,
            _ if code => out.push(c),
            '\\' => out.extend(chars.next()),
            ']' if chars.peek() == Some(&'(') => _ = chars.by_ref().find(|c| *c == ')'),
            '[' | ']' | '*' => {}
            '!' if chars.peek() == Some(&'[') => {}
            _ => out.push(c),
        }
    }
    out
}

/// The headings in `text`.
pub fn headings(text: &str) -> Vec<Heading> {
    let mut out: Vec<Heading> = Vec::new();
    let mut seen = HashMap::new();
    let mut add = |at, level, title: &str| {
        let slug = slug(title);
        let n = seen.entry(slug.clone()).or_insert(0);
        let slug = if *n == 0 { slug } else { format!("{slug}-{n}") };
        *n += 1;
        out.push(Heading {
            at,
            level,
            title: plain(title),
            slug,
        });
    };
    // What a file says about itself at its top is no text.
    let front = text.strip_prefix("---\n").and_then(|rest| {
        let end = rest.find("\n---\n")?;
        Some("---\n".len() + end + "\n---\n".len())
    });
    let from = front.unwrap_or(0);
    let mut last: Option<(usize, &str)> = None;
    for (at, line) in prose_lines(&text[from..]) {
        let at = from + at;
        let bare = line.trim();
        // Further in, it is code.
        let in_code = line.starts_with("    ") || line.starts_with('\t');
        let level = bare.len() - bare.trim_start_matches('#').len();
        let title = &bare[level..];
        let ends = title.is_empty() || title.starts_with([' ', '\t']);
        if (1..=6).contains(&level) && ends && !in_code {
            add(at, level, title.trim_end_matches('#'));
            last = None;
            continue;
        }
        let line_of = |c| !bare.is_empty() && bare.chars().all(|x| x == c);
        let under = if line_of('=') {
            Some(1)
        } else {
            line_of('-').then_some(2)
        };
        if let (Some((at, title)), Some(level)) = (last, under) {
            add(at, level, title);
        }
        // A line under a list, a quote or a table makes no heading.
        let other = ["- ", "* ", "+ ", ">", "|"];
        let other = in_code || other.iter().any(|mark| bare.starts_with(mark));
        last = (!bare.is_empty() && under.is_none() && !other).then_some((at, bare));
    }
    out
}

/// Where in `text` the character at `offset` of what an element shows is from. `nth` tells it
/// from others in `block` that show the same.
pub fn source_of(
    text: &str,
    block: Range<usize>,
    shown: &str,
    nth: usize,
    offset: usize,
) -> Option<usize> {
    let page = Rendered::new_with_transform(text, Dialect::new(), &transform(text));
    let source = |i: usize, range| page.source_ranges(text, i, range).into_iter().next();
    let mut found = page.texts().enumerate().filter_map(|(i, whole)| {
        let first = whole.chars().next()?.len_utf8();
        let within = block.contains(&source(i, 0..first)?.start);
        let at = within.then(|| whole.find(shown.trim_end())).flatten()?;
        Some((i, whole, at))
    });
    let (i, whole, at) = found.nth(nth)?;
    let at = floor(whole, at + offset);
    match whole[at..].chars().next() {
        Some(c) => source(i, at..at + c.len_utf8()).map(|r| r.start),
        None => {
            let last = whole.chars().next_back()?.len_utf8();
            source(i, at - last..at).map(|r| r.end)
        }
    }
}

/// Where in `text` the place `hit` is from, which is in `block`, drawn in what `under` names.
fn source_at(
    text: &str,
    block: Range<usize>,
    under: Option<&str>,
    hit: &TextHit,
    all: &[ElementInfo],
) -> Option<usize> {
    let shown = all.iter().find(|e| e.path == hit.path())?.text.as_deref()?;
    let before = all.iter().take_while(|e| e.path != hit.path());
    let same = before.filter(|e| {
        e.text.as_deref() == Some(shown) && under.is_none_or(|k| e.path.split('/').any(|p| p == k))
    });
    source_of(text, block, shown, same.count(), hit.offset())
}

/// The code blocks' copy buttons.
#[derive(Clone, Default)]
pub struct Copies {
    state: CopyButtonState,
    /// The block copied last.
    last: usize,
}

impl Copies {
    fn copied(&self) -> Option<usize> {
        self.state.is_copied().then_some(self.last)
    }

    /// Copies `source`, the code of block `i`.
    pub fn button(&self, i: usize, source: &str, k: &Kit) -> El {
        let source = source.to_owned();
        CopyButton::on_press_tx(move |s: &mut State, tx| {
            s.copies.last = i;
            tx.copy(source.clone());
            s.copies.state.trigger_tx(CopyButton::DEFAULT_DURATION, tx);
        })
        .copied(self.copied() == Some(i))
        .label("Copy code")
        .build(k)
    }
}

/// The length of the lines between `---` that a file may begin with.
pub fn front_matter(text: &str) -> Option<usize> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---\n").map(|i| i + 5);
    let end = end.or_else(|| rest.ends_with("\n---").then_some(rest.len()))?;
    Some(4 + end)
}

/// A tag at the start of `text`: its name with a slash if it closes, what it says, and its length.
fn tag(text: &str) -> Option<(String, &str, usize)> {
    if text.starts_with("<!--") {
        return Some(("!".into(), "", text.find("-->")? + 3));
    }
    let inner = text.strip_prefix('<')?;
    let slash = usize::from(inner.starts_with('/'));
    let name = &inner[slash..];
    let length = name.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(0);
    let mut quote = None;
    let end = inner.char_indices().find(|(_, c)| {
        match quote {
            Some(q) if *c == q => quote = None,
            None if "\"'".contains(*c) => quote = Some(*c),
            _ => {}
        }
        *c == '>' && quote.is_none()
    });
    let end = end?.0;
    // `<https://…>` is no tag, nor is `<T>` of any interest.
    let after = name[length..].chars().next()?;
    (length > 0 && (after.is_whitespace() || "/>".contains(after))).then(|| {
        let name = inner[..slash + length].to_lowercase();
        (name, &inner[slash + length..end], end + 2)
    })
}

fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attributes;
    while let Some(at) = rest.find('=') {
        let key = rest[..at].trim().rsplit(char::is_whitespace).next()?;
        let value = rest[at + 1..].trim_start();
        let (value, after) = match value.chars().next()? {
            q @ ('"' | '\'') => value[1..].split_once(q)?,
            _ => value.split_once(char::is_whitespace).unwrap_or((value, "")),
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(value);
        }
        rest = after;
    }
    None
}

/// Rewrites the HTML that Markdown files tend to hold as Markdown, since Rune leaves HTML out.
fn html(text: &str) -> Vec<InputEdit> {
    if !text.contains('<') {
        return Vec::new();
    }
    let mut edits = Vec::new();
    let mut links = Vec::new();
    // Up to here, a comment or tag that spans lines was dealt with.
    let mut done = 0;
    for (start, line) in prose_lines(text) {
        let mut at = start.max(done);
        let end = start + line.len();
        // Indentation in front of a tag would make what is left a code block.
        let mut only_tags = true;
        while at < end {
            let rest = &text[at..end];
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            if ticks > 0 {
                let close = rest[ticks..].find(&rest[..ticks]);
                at += close.map_or(ticks, |i| 2 * ticks + i);
                only_tags = false;
                continue;
            }
            // The first word of a Markdown destination may itself be a tag name.
            if rest.starts_with('<') {
                let before = text[..at].trim_end();
                if before.ends_with("](") || before.ends_with("]:") {
                    only_tags = false;
                    at += 1;
                    continue;
                }
            }
            let Some((name, attributes, length)) = tag(&text[at..]) else {
                let c = rest.chars().next().map_or(1, char::len_utf8);
                only_tags &= rest.starts_with([' ', '\t']);
                at += c;
                continue;
            };
            let with = match name.as_str() {
                "img" => attribute(attributes, "src").map(|src| {
                    let alt = attribute(attributes, "alt").unwrap_or_default();
                    let width = attribute(attributes, "width");
                    let width = width.and_then(|w| w.trim_end_matches("px").parse::<u32>().ok());
                    let width = width.map_or(String::new(), |w| format!("#width={w}"));
                    format!("![{}](<{src}{width}>)", alt.replace(['[', ']'], ""))
                }),
                "a" => {
                    let to = attribute(attributes, "href").unwrap_or_default();
                    links.push(to);
                    Some(if to.is_empty() { "" } else { "[" }.to_owned())
                }
                "/a" => Some(match links.pop() {
                    Some(to) if !to.is_empty() => format!("](<{to}>)"),
                    _ => String::new(),
                }),
                "br" => Some("\\\n".into()),
                "hr" => Some("\n\n---\n\n".into()),
                "b" | "strong" | "/b" | "/strong" => Some("**".into()),
                "i" | "em" | "/i" | "/em" => Some("*".into()),
                "code" | "/code" | "kbd" | "/kbd" => Some("`".into()),
                "summary" => Some("\n\n**".into()),
                "/summary" => Some("**\n\n".into()),
                "li" => Some("\n- ".into()),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let level = name[1..].parse().unwrap_or(1);
                    Some(format!("\n\n{} ", "#".repeat(level)))
                }
                "/h1" | "/h2" | "/h3" | "/h4" | "/h5" | "/h6" | "/p" | "/div" | "/center"
                | "/details" | "/ul" | "/ol" => Some("\n\n".into()),
                "!" | "p" | "div" | "center" | "details" | "ul" | "ol" | "/li" | "span"
                | "/span" | "sub" | "/sub" | "sup" | "/sup" | "picture" | "/picture" | "source"
                | "small" | "/small" => Some(String::new()),
                _ => None,
            };
            if let Some(with) = with {
                let from = if only_tags { start.max(done) } else { at };
                edits.push(InputEdit::new(from..at + length, with));
                done = at + length;
            } else {
                only_tags = false;
            }
            at += length;
        }
    }
    edits
}

/// `text` with its tags read as Markdown.
pub fn without_html(text: &str) -> String {
    let mut out = text.to_owned();
    for e in html(text).into_iter().rev() {
        out.replace_range(e.range, &e.replacement);
    }
    out
}

fn transform(text: &str) -> InputTransform {
    let front = front_matter(text).map(|n| text[..n].to_owned());
    let key = front.clone();
    InputTransform::new(move |part| {
        let Some(front) = front.as_deref().filter(|f| part.starts_with(f)) else {
            return html(part);
        };
        let close = front.trim_end().len() - 3;
        let mut edits = vec![
            InputEdit::new(0..3, "```yaml"),
            InputEdit::new(close..close + 3, "```"),
        ];
        edits.extend(html(&part[front.len()..]).into_iter().map(|e| {
            let range = e.range.start + front.len()..e.range.end + front.len();
            InputEdit::new(range, e.replacement)
        }));
        edits
    })
    .key(key)
}

/// The size and line height of each level of heading.
pub const HEADINGS: [(f32, f32); 6] = [
    (26.0, 34.0),
    (20.0, 28.0),
    (17.0, 25.0),
    (15.0, 23.0),
    (14.0, 22.0),
    (14.0, 22.0),
];

pub fn style(k: &Kit) -> MarkdownStyle {
    let font = |size: f32, line_height: f32, weight: f32| TextStyle {
        size,
        line_height,
        weight,
        ..k.ty.ui
    };
    let code = TextStyle {
        size: 12.5,
        line_height: 19.0,
        ..theme::code_font(k)
    };
    let c = &k.c;
    let style = MarkdownStyle::from_kit(k)
        .text(hex(TEXT))
        .muted(hex(MUTED))
        .body_font(font(14.0, 23.0, 400.0))
        .code_block_font(code)
        .code_block(hex(PANEL), hex(SEPARATOR))
        .inline_code_bg(hex("#262626"))
        .link(hex(MODIFIED))
        .rule(hex(SEPARATOR))
        .diagram_surface(hex(BG), hex(LINE), hex(PANEL))
        .table_outline(Some(hex(LINE)))
        .table_rules(hex(RULES))
        .table_column_rules(Some(hex(RULES)))
        .quote(hex(QUOTE), 3.0, 13.0, hex(TEXT))
        .task_checkbox(
            BOX,
            4.0,
            8.0,
            None,
            c.surface_weak,
            hex(TEXT),
            rune::Color::TRANSPARENT,
            hex(OUTLINE),
        )
        .syntax_theme(theme::syntax(k));
    let style = (1..)
        .zip(HEADINGS)
        .fold(style, |style, (level, (size, line_height))| {
            style
                .heading_font(level, font(size, line_height, 600.0))
                .heading_level_color(level, hex(if level == 6 { MUTED } else { TEXT }))
        });
    style
        .heading_rule(1, hex(SEPARATOR), 8.0)
        .heading_rule(2, hex(SEPARATOR), 6.0)
}

/// `text`, from the file at `path`, as it reads.
pub fn reader(s: &State, path: &str, text: &str, k: &Kit) -> Markdown {
    let (images, root, from) = (s.images.clone(), s.edits.root.clone(), path.to_owned());
    let (copies, kit) = (s.copies.clone(), k.clone());
    Markdown::new(text)
        .style(style(k))
        .input_transform(transform(text))
        .images(move |src| {
            // Fetching one would tell its server that the file was opened.
            let local = scheme(src).is_none() && !src.starts_with("//");
            let path = local.then(|| resolve(&from, src)).flatten()?;
            images.get(&root.join(path))
        })
        .image_frame(move |el, frame| {
            let (image, alt) = (frame.image.clone(), frame.alt.to_owned());
            let el = el.on_press(move |s: &mut State, _: &mut Tx| {
                s.zoom.reset();
                s.enlarged = Some((image.clone(), alt.clone()));
            });
            let asked = frame.src.rsplit_once("#width=");
            let asked = asked.and_then(|(_, w)| w.parse::<f32>().ok());
            let own = frame.image.intrinsic_size().map(|[w, _]| w);
            let framed = col().w_full().child(el);
            row().w_full().child(match asked.or(own) {
                Some(width) => framed.max_w(width),
                None => framed,
            })
        })
        .missing_image(MissingImage::AltText)
        .code_frame(move |card, code| {
            let source = code.source.trim_end_matches('\n');
            let button = copies.button(code.index, source, &kit);
            col()
                .key(format!("code-{}", code.index))
                .w_full()
                .child(card)
                .child(button.pin(None, Some(6.0), Some(6.0), None))
        })
        .code_frame_key(s.copies.copied())
        .on_link_tx(|s: &mut State, link, tx| s.follow(link, tx))
}

/// The picture that was pressed, as large as the window allows.
pub fn enlarged(s: &State, window: [f32; 2], k: &Kit) -> Option<El> {
    let (image, alt) = s.enlarged.as_ref()?;
    let [w, h] = image.size()?;
    let picture = el()
        .key("enlarged picture")
        .role("image")
        .label(alt.clone())
        .pixels(image.pixels());
    let preview = Preview::new(|s: &mut State| &mut s.zoom, [w as f32, h as f32], picture)
        .label(if alt.is_empty() { "Picture" } else { alt })
        .on_close(|s: &mut State, _| s.enlarged = None);
    let preview = preview.build(&s.zoom, k, window, false);
    let behind = el().key("enlarged").fill(hex(BG).alpha(0.92));
    let behind = behind.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    Some(behind.child(preview))
}

impl State {
    /// Shows the open Markdown file in another way.
    pub fn show_as(&mut self, shown: As, tx: &mut Tx) {
        let Some(b) = self.buffers.current_mut().filter(|b| is_markdown(&b.path)) else {
            return;
        };
        b.shown = shown;
        b.edit.clear_concealed();
        b.edit.clear_replacements();
        self.buffers.restore_scroll(tx);
        self.buffers.focus();
    }

    /// Edits the source of a block that is drawn in the page, from where it was pressed.
    pub fn edit_drawn(&mut self, under: String, block: Range<usize>, into: usize, tx: &mut Tx) {
        let Some(point) = tx.press_point() else {
            return;
        };
        let (x, y) = (point.window_x, point.window_y);
        tx.text_at_in(under.clone(), x, y, true, move |_: &mut State, hit, tx| {
            tx.read_elements(move |s: &mut State, all, _| {
                let Some(b) = s.buffers.current_mut() else {
                    return;
                };
                let text = &b.edit.text;
                let at = hit.and_then(|hit| source_at(text, block, Some(&under), &hit, all));
                b.edit.set_caret(at.unwrap_or(into));
                b.edit.focused = true;
            });
        });
    }

    /// Scrolls to the heading that links call `slug`.
    fn go_to_heading(&mut self, slug: &str, tx: &mut Tx) {
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        let headings = headings(&b.edit.text);
        if let Some(heading) = headings.into_iter().find(|h| h.slug == slug) {
            b.edit.set_caret(heading.at);
            b.edit.focused = false;
            live::scroll_to_caret(b.id, tx);
        }
    }

    /// Goes where a link in the open file leads.
    pub fn follow(&mut self, link: &str, tx: &mut Tx) {
        let Some(from) = self.buffers.current().map(|b| b.path.clone()) else {
            return;
        };
        if let Some(scheme) = scheme(link) {
            if matches!(scheme, "http" | "https" | "mailto") {
                let _ = tx.open_url(link);
            }
            return;
        }
        let heading = link.split_once('#').map(|(_, h)| percent(h));
        if link.starts_with('#') {
            self.go_to_heading(&heading.unwrap_or_default().to_lowercase(), tx);
            return;
        }
        let path = resolve(&from, link).filter(|p| self.edits.root.join(p).is_file());
        let Some(path) = path else {
            let message = format!("{link} is not a file in this folder.");
            self.edits.ask = Some(Ask::Notice("Can\u{2019}t follow this link", message));
            return;
        };
        let line = heading
            .as_deref()
            .and_then(|h| h.strip_prefix('L')?.parse().ok());
        self.open(&path, line, true, tx);
        if is_markdown(&path)
            && line.is_none()
            && self.buffers.current().is_some_and(|b| b.path == path)
        {
            self.show_as(As::Page, tx);
            if let Some(heading) = heading {
                self.go_to_heading(&heading.to_lowercase(), tx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_stay_in_the_folder() {
        let to = |from, to| resolve(from, to);
        assert_eq!(
            to("docs/a.md", "b%20c.md#x").as_deref(),
            Some("docs/b c.md")
        );
        assert_eq!(
            to("docs/a.md", "../src/./x.rs").as_deref(),
            Some("src/x.rs")
        );
        assert_eq!(to("docs/a.md", "/x.png").as_deref(), Some("x.png"));
        assert_eq!(to("docs/a.md", "../../x"), None);
        assert_eq!(scheme("https://a"), Some("https"));
        assert_eq!(scheme("a/b:c"), None);
    }

    #[test]
    fn names_headings_as_github_does() {
        let text = "# The `code` & [link](to/x)\n```\n# not one\n```\nTitle\n---\n## Same\n## Same ##\n#no\n";
        let got = headings(text);
        let keys: Vec<_> = got.iter().map(|h| h.slug.as_str()).collect();
        assert_eq!(keys, ["the-code--link", "title", "same", "same-1"]);
        assert!(text[got[1].at..].starts_with("Title"));
        assert_eq!(
            (got[0].title.as_str(), got[0].level),
            ("The code & link", 1)
        );
        assert_eq!(got[1].level, 2);
        let text = "---\ntitle: x\n---\n- a\n---\n    # code\n\nA **b** `*c*` \\*\n===\n";
        let got = headings(text);
        let got: Vec<_> = got.iter().map(|h| (h.title.as_str(), h.level)).collect();
        assert_eq!(got, [("A b *c* *", 1)]);
    }

    #[test]
    fn reads_html_as_markdown() {
        assert_eq!(
            without_html(
                "<p align=\"center\">\n    <img width='90' src=\"a b.png\" alt=\"[x]\">\n</p>\n"
            ),
            "\n![x](<a b.png#width=90>)\n\n\n\n"
        );
        assert_eq!(
            without_html("<a href=\"x\"><b>y</b></a> <br/>"),
            "[**y**](<x>) \\\n"
        );
        assert_eq!(without_html("a <!-- b\nc --> d"), "a  d");
        for same in [
            "`<b>` Vec<T> <https://a> 1 < 2",
            "```\n<b>\n```\n",
            "<unknown>",
            "[a](<a b.png>)",
            "[b]: <b c.md>",
            "![x](  <img file.jpg>)",
        ] {
            assert_eq!(without_html(same), same);
        }
    }

    #[test]
    fn finds_where_shown_text_is_from() {
        let text = "# One *two*\n\n- same **x**\n- same **x**\n\nsame x\n";
        let list = text.find("- same").unwrap();
        let end = text.find("\n\nsame").unwrap();
        let find = |block, nth, offset| source_of(text, block, "same x", nth, offset);
        assert_eq!(source_of(text, 0..list, "One two", 0, 4), Some(7));
        assert_eq!(find(list..end, 0, 5), Some(list + 9));
        assert_eq!(find(list..end, 1, 0), text.rfind("- same").map(|i| i + 2));
        assert_eq!(find(end..text.len(), 0, 6), Some(text.len() - 1));
        assert_eq!(find(0..list, 0, 0), None);
    }

    #[test]
    fn finds_front_matter() {
        assert_eq!(front_matter("---\na: b\n---\nc"), Some(13));
        assert_eq!(front_matter("---\na: b\n---"), Some(12));
        assert_eq!(front_matter("---\na\n"), None);
        assert_eq!(front_matter("a\n---\nb\n---\n"), None);
    }
}
