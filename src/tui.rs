//! The TUI: one column per channel side by side, with an input box below.
//!
//! The screen is redrawn from [`App`], which gets the same calls as [`crate::output::Output`]:
//! `begin` a question, `delta` text per channel, `answer` per channel, `end` the question.

use std::cell::RefCell;
use std::io::stdout;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, EventStream, KeyCode,
    KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags, MouseButton, MouseEvent, MouseEventKind,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use futures_util::StreamExt;
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};
use unicode_width::UnicodeWidthChar;

use crate::{
    Answer, Channel, Clients, Image,
    config::{ColorMode, ThemeConfig},
    markdown::{self, MdLine},
    syntax,
};

/// Lines one wheel tick scrolls.
const WHEEL_LINES: i32 = 3;

/// The input box grows with its text up to this many rows, then scrolls.
const INPUT_ROWS: usize = 8;

const HELP: &str = "Enter send · Shift/Alt-Enter or Ctrl-J new line · click a link to open · drag or double-click to copy · Ctrl-O this column only · ↑ ↓ history · wheel PgUp PgDn scroll · Tab column · /new · Ctrl-C stop / quit";

/// The TUI's colors, from the `[theme]` config section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// False draws no colors: highlights use reverse video, which NO_COLOR keeps.
    pub color: bool,
    pub question: Color,
    pub question_bg: Color,
    pub accent: Color,
    pub code: Color,
    pub code_bg: Color,
    /// The syntect theme for code blocks, or `None` for no syntax colors.
    pub code_theme: Option<&'static str>,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            color: true,
            question: Color::Rgb(30, 64, 112),
            question_bg: Color::Rgb(228, 236, 252),
            accent: Color::Blue,
            code: Color::Rgb(30, 41, 59),
            code_bg: Color::Rgb(241, 245, 249),
            code_theme: Some(syntax::DEFAULT_THEME),
        }
    }
}

impl Theme {
    /// The theme for config `c`; `no_color` is the value of `$NO_COLOR`.
    pub fn from_config(c: &ThemeConfig, no_color: Option<&str>) -> Result<Self> {
        let d = Self::default();
        let parse = |key: &str, v: &Option<String>, default: Color| -> Result<Color> {
            match v {
                None => Ok(default),
                Some(v) => v.parse().map_err(|_| anyhow::anyhow!("[theme] {key}: unknown color {v:?}")),
            }
        };
        let dark = c.code_theme.as_deref().is_some_and(|s| s.ends_with(".dark") || s == "Solarized (dark)");
        let code_bg = parse("code_bg", &c.code_bg, if dark { Color::Indexed(235) } else { d.code_bg })?;
        let dark_band = match code_bg {
            Color::Rgb(r, g, b) => 3 * u16::from(r) + 6 * u16::from(g) + u16::from(b) < 1280,
            Color::Indexed(232..=243) | Color::Black | Color::DarkGray => true,
            _ => false,
        };
        Ok(Self {
            color: match c.color {
                ColorMode::Auto => no_color.is_none_or(str::is_empty),
                ColorMode::Always => true,
                ColorMode::Never => false,
            },
            question: parse("question", &c.question, d.question)?,
            question_bg: parse("question_bg", &c.question_bg, d.question_bg)?,
            accent: parse("accent", &c.accent, d.accent)?,
            code: parse("code", &c.code, if dark_band { Color::Indexed(252) } else { d.code })?,
            code_bg,
            code_theme: match c.code_theme.as_deref() {
                None if dark_band => Some("base16-ocean.dark"),
                None => d.code_theme,
                Some("none") => None,
                Some(name) => Some(syntax::theme(name).map(|t| t.0).ok_or_else(|| {
                    anyhow::anyhow!(
                        "[theme] code_theme: unknown theme {name:?}; use \"none\" or one of: {}",
                        syntax::theme_names().join(", ")
                    )
                })?),
            },
        })
    }

    /// How answer markdown is drawn. Code gets a fixed text color on its band, so it
    /// reads on dark and light terminals alike.
    fn markdown(&self) -> markdown::Styles {
        let dim = Style::new().fg(Color::DarkGray);
        if !self.color {
            return markdown::Styles {
                color: false,
                heading: Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                quote: Style::new().add_modifier(Modifier::ITALIC),
                ..Default::default()
            };
        }
        let code = Style::new().fg(self.code).bg(self.code_bg);
        markdown::Styles {
            color: true,
            heading: Style::new().fg(self.accent).add_modifier(Modifier::BOLD),
            bullet: Style::new().fg(self.accent),
            code,
            fence: code.add_modifier(Modifier::BOLD),
            quote: dim.add_modifier(Modifier::ITALIC),
            rule: dim,
            code_theme: self.code_theme.and_then(syntax::theme).map(|t| t.1),
        }
    }
}

pub async fn run(
    mut clients: Clients,
    first: Option<String>,
    images: Vec<Image>,
    live: bool, sources: bool, theme: Theme) -> Result<()> {
    // crossterm drops every color when NO_COLOR is set; the theme has the last word.
    crossterm::style::Colored::set_ansi_color_disabled(!theme.color);
    let app = RefCell::new(App::new(&clients.channels(), live, sources, theme));
    if let Some(q) = &first {
        app.borrow_mut().input.remember(q);
    }
    let mut term = ratatui::try_init()?;
    let _ = crossterm::execute!(stdout(), EnableBracketedPaste, EnableMouseCapture);
    // Terminals with the kitty keyboard protocol (Ghostty, kitty, WezTerm, iTerm2 with
    // CSI u on) then report Shift-Enter apart from Enter. Elsewhere Alt-Enter and Ctrl-J
    // still insert a new line.
    let enhanced = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    if enhanced {
        let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
        let _ = crossterm::execute!(stdout(), PushKeyboardEnhancementFlags(flags));
    }
    let r = event_loop(&mut term, &mut clients, first, images, &app).await;
    if enhanced {
        let _ = crossterm::execute!(stdout(), PopKeyboardEnhancementFlags);
    }
    let _ = crossterm::execute!(stdout(), DisableBracketedPaste, DisableMouseCapture);
    ratatui::restore();
    r
}

async fn event_loop(
    term: &mut DefaultTerminal,
    clients: &mut Clients,
    first: Option<String>,
    mut images: Vec<Image>,
    app: &RefCell<App>,
) -> Result<()> {
    let mut events = EventStream::new();
    let mut pending = first;
    loop {
        if let Some(q) = pending.take() {
            match q.as_str() {
                "/exit" | "/quit" => return Ok(()),
                "/new" => {
                    clients.reset();
                    app.borrow_mut().new_conversation();
                }
                "/help" => app.borrow_mut().notice = Some(HELP.into()),
                "/all" => app.borrow_mut().set_solo(None),
                _ if q == "/only" || q.starts_with("/only ") => {
                    let mut a = app.borrow_mut();
                    let name = q["/only".len()..].trim();
                    let i = if name.is_empty() { Some(a.focus) } else { a.pane_named(name) };
                    match i {
                        Some(i) => a.set_solo(Some(i)),
                        None => a.notice = Some(format!("no channel {name} in this run")),
                    }
                }
                _ => {
                    // `--image` goes with the first question only.
                    let images = std::mem::take(&mut images);
                    if ask_turn(term, &mut events, clients, &q, &images, app).await? {
                        return Ok(());
                    }
                }
            }
        }
        term.draw(|f| app.borrow_mut().draw(f))?;
        let Some(ev) = events.next().await else { return Ok(()) };
        let action = app.borrow_mut().handle(ev?);
        match app.borrow_mut().effect(action) {
            Action::Submit(q) => pending = Some(q),
            Action::Quit | Action::Stop => return Ok(()),
            _ => {}
        }
    }
}

/// Asks `q` on every channel and keeps the screen live until all answers are in or the
/// user stops them. Returns true if the user quit.
async fn ask_turn(
    term: &mut DefaultTerminal,
    events: &mut EventStream,
    clients: &mut Clients,
    q: &str,
    images: &[Image],
    app: &RefCell<App>,
) -> Result<bool> {
    app.borrow_mut().begin(q);
    let only = app.borrow().solo_channel();
    let on_delta = |ch, d: &str| app.borrow_mut().delta(ch, d);
    let mut tasks = clients.ask_each(q, images, &on_delta, only);
    // Deltas arrive inside the channel futures; redraw on a timer to show them.
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    let mut quit = false;
    loop {
        term.draw(|f| app.borrow_mut().draw(f))?;
        tokio::select! {
            next = tasks.next() => match next {
                Some((ch, r)) => app.borrow_mut().answer(ch, r),
                None => break,
            },
            ev = events.next() => match ev {
                Some(ev) => {
                    let action = app.borrow_mut().handle(ev?);
                    match app.borrow_mut().effect(action) {
                        Action::Stop => break,
                        Action::Quit => {
                            quit = true;
                            break;
                        }
                        _ => {}
                    }
                }
                None => break,
            },
            _ = tick.tick() => {}
        }
    }
    drop(tasks);
    app.borrow_mut().end();
    Ok(quit)
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    None,
    Submit(String),
    /// Stop the answers still coming (Ctrl-C while answering).
    Stop,
    Quit,
    /// Put this text on the clipboard.
    Copy(String),
    /// Open this URL in the default browser.
    Open(String),
}

/// A text selection in one pane, between two (logical line, char) points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selection {
    pane: usize,
    anchor: (usize, usize),
    head: (usize, usize),
    dragged: bool,
}

impl Selection {
    /// The selected range, first point first; both ends included.
    fn range(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }
}

/// Two clicks this close together on one answer copy the whole answer.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

struct App {
    panes: Vec<Pane>,
    focus: usize,
    input: Input,
    busy: bool,
    /// Show answer text as it arrives (stream), or only when complete (text).
    live: bool,
    sources: bool,
    /// One-off message in the status line; cleared by the next key.
    notice: Option<String>,
    /// Tests freeze the time shown in titles; `None` is the real clock.
    clock: Option<Instant>,
    /// Show only this pane, full width, and ask only its channel.
    solo: Option<usize>,
    sel: Option<Selection>,
    /// The last plain click: when, which pane, which logical line.
    last_click: Option<(Instant, usize, usize)>,
}

struct Pane {
    ch: Channel,
    blocks: Vec<Entry>,
    /// First visible line, or `None` to follow the end.
    scroll: Option<u16>,
    /// Set by `draw`: the largest useful `scroll`, the visible height, and where the
    /// pane is on screen (for mouse events).
    max_scroll: u16,
    height: u16,
    area: Rect,
    /// Set by `draw`: what is on screen, for mouse events.
    view: View,
    theme: Theme,
}

/// A pane's text as last drawn: unwrapped lines, and the screen rows they wrap into.
#[derive(Default)]
struct View {
    lines: Vec<ViewLine>,
    rows: Vec<Row>,
    inner: Rect,
}

struct ViewLine {
    chars: Vec<char>,
    style: Style,
    /// Styles for char ranges, on top of `style` (bold, inline code, ...).
    spans: Vec<(usize, usize, Style)>,
    /// The block (turn) the line belongs to.
    block: Option<usize>,
    /// Char ranges that link somewhere, and where: bare URLs and `[text](url)` links.
    links: Vec<(usize, usize, String)>,
}

/// One screen row: chars `start..end` of line `line`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    line: usize,
    start: usize,
    end: usize,
}

enum Entry {
    Turn(Turn),
    Note(String),
}

struct Turn {
    question: String,
    text: String,
    state: TurnState,
    started: Instant,
    /// Time to the first piece of text, and to the end (answer, error or stop).
    first: Option<Duration>,
    took: Option<Duration>,
}

impl Turn {
    /// `first 1.2s · total 3.4s`: time to the first text and total time, counting up while answering.
    fn timing(&self, now: Instant) -> String {
        let total = self.took.unwrap_or_else(|| now.saturating_duration_since(self.started));
        match self.first {
            Some(f) => format!("first {} · total {}", secs(f), secs(total)),
            None => format!("total {}", secs(total)),
        }
    }
}

/// `0.8s`, `12.3s`, `1m05s`.
fn secs(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 60.0 { format!("{s:.1}s") } else { format!("{}m{:02}s", d.as_secs() / 60, d.as_secs() % 60) }
}

enum TurnState {
    Answering,
    Done { related: Vec<String>, sources: Option<String> },
    Failed(String),
    Stopped,
}

impl App {
    fn new(channels: &[Channel], live: bool, sources: bool, theme: Theme) -> Self {
        let panes = channels
            .iter()
            .map(|&ch| Pane {
                ch,
                blocks: vec![],
                scroll: None,
                max_scroll: 0,
                height: 0,
                area: Rect::default(),
                view: View::default(),
                theme,
            })
            .collect();
        Self {
            panes,
            focus: 0,
            input: Input::default(),
            busy: false,
            live,
            sources,
            notice: None,
            clock: None,
            solo: None,
            sel: None,
            last_click: None,
        }
    }

    /// The channel asked alone, in single-column mode.
    fn solo_channel(&self) -> Option<Channel> {
        self.solo.and_then(|i| self.panes.get(i)).map(|p| p.ch)
    }

    /// The pane of the channel called `name` (its id such as `kimi`, or its label).
    fn pane_named(&self, name: &str) -> Option<usize> {
        self.panes.iter().position(|p| p.ch.id().eq_ignore_ascii_case(name) || p.ch.label() == name)
    }

    /// Shows and asks only pane `i`, or every pane again with `None`.
    fn set_solo(&mut self, i: Option<usize>) {
        self.solo = i.filter(|&i| i < self.panes.len());
        self.sel = None;
        self.notice = Some(match self.solo {
            Some(i) => {
                self.focus = i;
                format!("only {} now; Ctrl-O or /all for every channel, Tab for the next one", self.panes[i].ch.label())
            }
            None => "every channel now".into(),
        });
    }

    fn begin(&mut self, question: &str) {
        self.busy = true;
        let solo = self.solo;
        for (i, p) in self.panes.iter_mut().enumerate() {
            if solo.is_some_and(|s| s != i) {
                continue;
            }
            p.blocks.push(Entry::Turn(Turn {
                question: question.into(),
                text: String::new(),
                state: TurnState::Answering,
                started: Instant::now(),
                first: None,
                took: None,
            }));
            p.scroll = None;
        }
    }

    fn turn(&mut self, ch: Channel) -> Option<&mut Turn> {
        let pane = self.panes.iter_mut().find(|p| p.ch == ch)?;
        match pane.blocks.last_mut() {
            Some(Entry::Turn(t)) if matches!(t.state, TurnState::Answering) => Some(t),
            _ => None,
        }
    }

    fn delta(&mut self, ch: Channel, text: &str) {
        if let Some(t) = self.turn(ch) {
            if t.first.is_none() && !text.trim().is_empty() {
                t.first = Some(t.started.elapsed());
            }
            t.text.push_str(text);
        }
    }

    fn answer(&mut self, ch: Channel, r: Result<Answer>) {
        let Some(t) = self.turn(ch) else { return };
        t.took = Some(t.started.elapsed());
        t.state = match r {
            Ok(a) => {
                t.text = a.text;
                TurnState::Done { related: a.related, sources: a.sources }
            }
            Err(e) => TurnState::Failed(format!("{e:#}")),
        };
    }

    /// Ends the question; channels still answering are marked stopped.
    fn end(&mut self) {
        self.busy = false;
        for p in &mut self.panes {
            if let Some(Entry::Turn(t)) = p.blocks.last_mut()
                && matches!(t.state, TurnState::Answering)
            {
                t.took = Some(t.started.elapsed());
                t.state = TurnState::Stopped;
            }
        }
    }

    fn new_conversation(&mut self) {
        for p in &mut self.panes {
            p.blocks.push(Entry::Note("── new conversation ──".into()));
            p.scroll = None;
        }
    }

    fn handle(&mut self, ev: Event) -> Action {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Event::Paste(s) => {
                self.input.insert_str(&s.replace("\r\n", "\n").replace('\r', "\n"));
                Action::None
            }
            Event::Mouse(m) => self.mouse(m),
            _ => Action::None,
        }
    }

    /// Mouse: the wheel scrolls the column under the pointer; a click focuses it and
    /// opens the link under it; a drag selects text and copies it; a double-click copies
    /// the whole answer.
    fn mouse(&mut self, m: MouseEvent) -> Action {
        let at = Position::new(m.column, m.row);
        let pane_at = self.panes.iter().position(|p| p.area.contains(at));
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                if let Some(i) = pane_at {
                    self.scroll_pane(i, if m.kind == MouseEventKind::ScrollUp { -WHEEL_LINES } else { WHEEL_LINES });
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.sel = None;
                let Some(i) = pane_at else { return Action::None };
                self.focus = i;
                if let Some((line, ch, _)) = self.panes[i].hit(m.column, m.row, false) {
                    self.sel = Some(Selection { pane: i, anchor: (line, ch), head: (line, ch), dragged: false });
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(mut sel) = self.sel else { return Action::None };
                // Dragging past the top or bottom scrolls the pane.
                let inner = self.panes[sel.pane].view.inner;
                if m.row < inner.y {
                    self.scroll_pane(sel.pane, -1);
                } else if m.row >= inner.y + inner.height {
                    self.scroll_pane(sel.pane, 1);
                }
                if let Some((line, ch, _)) = self.panes[sel.pane].hit(m.column, m.row, true) {
                    sel.head = (line, ch);
                    sel.dragged = true;
                    self.sel = Some(sel);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let Some(sel) = self.sel else { return Action::None };
                let pane = &self.panes[sel.pane];
                if sel.dragged && sel.anchor != sel.head {
                    // The highlight stays until the next click or key.
                    return Action::Copy(pane.text_between(sel.range()));
                }
                self.sel = None;
                let (line, ch) = sel.anchor;
                let block = pane.view.lines.get(line).and_then(|l| l.block);
                let double = self.last_click.is_some_and(|(t, p, l)| {
                    t.elapsed() < DOUBLE_CLICK && p == sel.pane && pane.view.lines.get(l).and_then(|l| l.block) == block
                });
                if double {
                    self.last_click = None;
                    if let Some(Entry::Turn(t)) = block.and_then(|b| pane.blocks.get(b))
                        && !t.text.trim().is_empty()
                    {
                        return Action::Copy(t.text.trim().to_string());
                    }
                    return Action::None;
                }
                self.last_click = Some((Instant::now(), sel.pane, line));
                if let Some(url) = pane.link_at(line, ch) {
                    return Action::Open(url);
                }
            }
            _ => {}
        }
        Action::None
    }

    /// Carries out the actions that reach outside the TUI; passes the others on.
    fn effect(&mut self, a: Action) -> Action {
        match a {
            Action::Copy(text) => {
                let lines = text.lines().count().max(1);
                self.notice = Some(match copy_to_clipboard(&text) {
                    Ok(()) => format!("copied {lines} line(s), {} chars", text.chars().count()),
                    Err(e) => format!("copy failed: {e:#}"),
                });
                Action::None
            }
            Action::Open(url) => {
                self.notice = Some(match open_url(&url) {
                    Ok(()) => format!("opened {url}"),
                    Err(e) => format!("could not open {url}: {e:#}"),
                });
                Action::None
            }
            a => a,
        }
    }

    fn key(&mut self, k: KeyEvent) -> Action {
        self.notice = None;
        self.sel = None;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c') if ctrl => return if self.busy { Action::Stop } else { Action::Quit },
            KeyCode::Char('d') if ctrl && self.input.text.is_empty() => return Action::Quit,
            // A new line in the question. Plain Enter sends it.
            KeyCode::Enter if k.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL) => {
                self.input.insert_str("\n");
            }
            KeyCode::Char('j') if ctrl => self.input.insert_str("\n"),
            KeyCode::Enter => {
                let q = self.input.text.trim().to_string();
                if !q.is_empty() && self.busy {
                    self.notice = Some("still answering; press Ctrl-C to stop".into());
                } else if !q.is_empty() {
                    self.input.take();
                    self.input.remember(&q);
                    return Action::Submit(q);
                }
            }
            KeyCode::Char('o') if ctrl => {
                let next = if self.solo.is_some() { None } else { Some(self.focus) };
                self.set_solo(next);
            }
            KeyCode::Tab | KeyCode::BackTab if !self.panes.is_empty() => {
                let n = self.panes.len();
                let step = if k.code == KeyCode::Tab { 1 } else { n - 1 };
                self.focus = (self.focus + step) % n;
                // In single-column mode Tab moves to the next channel.
                if self.solo.is_some() {
                    self.set_solo(Some(self.focus));
                }
            }
            KeyCode::Up if k.modifiers.contains(KeyModifiers::SHIFT) => self.scroll(-1),
            KeyCode::Down if k.modifiers.contains(KeyModifiers::SHIFT) => self.scroll(1),
            // In a question of several lines ↑ ↓ move between them; past its first or
            // last line they go through the questions sent before.
            KeyCode::Up => {
                if !self.input.line_up() {
                    self.input.older();
                }
            }
            KeyCode::Down => {
                if !self.input.line_down() {
                    self.input.newer();
                }
            }
            KeyCode::PageUp => self.scroll_page(-1),
            KeyCode::PageDown => self.scroll_page(1),
            _ => self.input.key(k),
        }
        Action::None
    }

    fn scroll_page(&mut self, dir: i32) {
        let h = self.panes.get(self.focus).map_or(1, |p| i32::from(p.height / 2).max(1));
        self.scroll(dir * h);
    }

    fn scroll(&mut self, by: i32) {
        self.scroll_pane(self.focus, by);
    }

    fn scroll_pane(&mut self, i: usize, by: i32) {
        let Some(p) = self.panes.get_mut(i) else { return };
        let at = i32::from(p.scroll.unwrap_or(p.max_scroll));
        let to = (at + by).clamp(0, i32::from(p.max_scroll));
        // Reaching the end follows new text again.
        p.scroll = (to < i32::from(p.max_scroll)).then_some(to as u16);
    }

    fn draw(&mut self, f: &mut Frame) {
        let inset = gutter(f.area().width);
        let rows = self.input.rows(f.area().width.saturating_sub(2 + 2 * inset)).len().min(INPUT_ROWS);
        let input_height = u16::try_from(rows).unwrap_or(1) + 2;
        let [top, input, status] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(input_height), Constraint::Length(1)])
                .areas(f.area());
        let now = self.clock.unwrap_or_else(Instant::now);
        let shown: Vec<usize> = match self.solo {
            Some(i) => vec![i],
            None => (0..self.panes.len()).collect(),
        };
        let cols = Layout::horizontal(vec![Constraint::Fill(1); shown.len().max(1)]).split(top);
        for (i, p) in self.panes.iter_mut().enumerate() {
            let Some(k) = shown.iter().position(|&s| s == i) else {
                // Hidden in single-column mode: nothing on screen to click.
                p.area = Rect::default();
                p.view.inner = Rect::default();
                continue;
            };
            let sel = self.sel.filter(|s| s.pane == i).map(|s| s.range());
            p.draw(f, cols[k], i == self.focus, now, self.live, self.sources, sel);
        }
        self.draw_input(f, input);
        let toggle = if self.solo.is_some() { "Ctrl-O all" } else { "Ctrl-O solo" };
        let mut hints = String::new();
        for hint in ["Enter send", "Shift-Enter newline", toggle, "Tab switch", "Drag copy", "/new", "/help"] {
            let sep = if hints.is_empty() { "" } else { "   ·   " };
            if hints.chars().count() + sep.chars().count() + hint.len() > usize::from(status.width) {
                break;
            }
            hints.push_str(sep);
            hints.push_str(hint);
        }
        let footer = match &self.notice {
            Some(text) => Paragraph::new(text.as_str()),
            None => Paragraph::new(hints).centered(),
        };
        f.render_widget(footer.fg(Color::DarkGray), status);
    }

    fn draw_input(&self, f: &mut Frame, area: Rect) {
        let title = match (self.busy, self.solo_channel()) {
            (true, _) => " answering… (Ctrl-C to stop) ".to_string(),
            (false, Some(ch)) => format!(" ask {} only (Ctrl-O for all) ", ch.label()),
            (false, None) => " ask ".to_string(),
        };
        let accent = self.panes.first().map_or(Theme::default().accent, |p| p.theme.accent);
        let pad = gutter(area.width);
        let block = Block::bordered().border_type(BorderType::Rounded).padding(ratatui::widgets::Padding::horizontal(pad))
            .title(title).border_style(Style::new().fg(accent));
        let inner = block.inner(area);
        let (shown, (x, y)) = self.input.view(inner.width, inner.height);
        f.render_widget(Paragraph::new(shown.into_iter().map(Line::from).collect::<Vec<_>>()).block(block), area);
        f.set_cursor_position(Position::new(inner.x + x, inner.y + y));
    }
}

/// Leave narrow split panes compact; give long lines room on both sides.
fn gutter(width: u16) -> u16 {
    match width {
        0..=33 => 0,
        34..=71 => 1,
        72..=119 => 2,
        _ => 4,
    }
}

impl Pane {
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        f: &mut Frame,
        area: Rect,
        focused: bool,
        now: Instant,
        live: bool,
        sources: bool,
        sel: Option<((usize, usize), (usize, usize))>,
    ) {
        let (mark, color) = match self.blocks.last() {
            Some(Entry::Turn(t)) => match t.state {
                TurnState::Answering => ("…", Color::Yellow),
                TurnState::Done { .. } => ("✓", Color::Green),
                TurnState::Failed(_) => ("✗", Color::Red),
                TurnState::Stopped => ("■", Color::DarkGray),
            },
            _ => ("", Color::DarkGray),
        };
        // Like a selected browser tab: the focused column has a rounded border in the accent
        // color and its name on a tab of it (reverse video, so the text takes the
        // terminal's background); the others recede to a thin gray border and a gray name.
        // This is the column Ctrl-O, Shift-↑ ↓ and PgUp/PgDn act on.
        let accent = self.theme.accent;
        let (border, border_type, name) = if focused {
            (
                Style::new().fg(accent),
                BorderType::Rounded,
                Style::new().fg(accent).add_modifier(Modifier::BOLD | Modifier::REVERSED),
            )
        } else {
            (Style::new().fg(Color::DarkGray), BorderType::Plain, Style::new().fg(Color::DarkGray))
        };
        let mut title = vec![
            Span::styled(format!(" {} ", self.ch.label()), name),
            Span::styled(mark, Style::new().fg(color)),
            Span::raw(" "),
        ];
        if let Some(Entry::Turn(t)) = self.blocks.last() {
            let timing = if area.width >= 40 { t.timing(now) } else {
                secs(t.took.unwrap_or_else(|| now.saturating_duration_since(t.started)))
            };
            title.push(Span::styled(timing, Style::new().fg(Color::DarkGray)));
            title.push(Span::raw(" "));
        }
        let title = Line::from(title);
        let pad = ratatui::widgets::Padding::horizontal(gutter(area.width));
        let block = Block::bordered().border_type(border_type).padding(pad).title(title).border_style(border);
        let inner = block.inner(area);
        let width = usize::from(inner.width.max(1));
        let mut view = View { inner, ..Default::default() };
        for (i, (md, block)) in self.lines(live, sources, width, inner.height >= 8).into_iter().enumerate() {
            let MdLine { chars, style, spans, mut links } = md;
            view.rows.extend(wrap_ranges(&chars, width).into_iter().map(|(start, end)| Row { line: i, start, end }));
            for (s, e) in find_links(&chars) {
                if !links.iter().any(|&(a, b, _)| a < e && s < b) {
                    links.push((s, e, chars[s..e].iter().collect()));
                }
            }
            view.lines.push(ViewLine { chars, style, spans, block, links });
        }
        let total = u16::try_from(view.rows.len()).unwrap_or(u16::MAX);
        self.height = inner.height;
        self.area = area;
        self.max_scroll = total.saturating_sub(inner.height);
        let top = self.top();
        let shown = view.rows.iter().skip(top).take(usize::from(inner.height));
        let lines: Vec<Line> = shown.map(|r| render_row(&view.lines[r.line], r, sel, width)).collect();
        f.render_widget(Paragraph::new(lines), inner);
        f.render_widget(block, area);
        self.view = view;
    }

    /// The first row on screen.
    fn top(&self) -> usize {
        usize::from(self.scroll.map_or(self.max_scroll, |s| s.min(self.max_scroll)))
    }

    /// The (line, char) under screen cell (`col`, `row`), and whether a char is there.
    /// With `clamp`, points outside the text area snap to its nearest edge.
    fn hit(&self, col: u16, row: u16, clamp: bool) -> Option<(usize, usize, bool)> {
        let inner = self.view.inner;
        if inner.height == 0 || inner.width == 0 {
            return None;
        }
        if !clamp && !inner.contains(Position::new(col, row)) {
            return None;
        }
        let y = row.clamp(inner.y, inner.y + inner.height - 1) - inner.y;
        let r = self.top() + usize::from(y);
        let rr = match self.view.rows.get(r) {
            Some(rr) => rr,
            None if clamp => self.view.rows.last()?,
            None => return None,
        };
        let x = usize::from(col.saturating_sub(inner.x));
        let chars = &self.view.lines[rr.line].chars;
        let (mut used, mut i) = (0, rr.start);
        while i < rr.end {
            let w = chars[i].width().unwrap_or(0);
            if used + w > x {
                break;
            }
            used += w;
            i += 1;
        }
        let on_text = i < rr.end;
        Some((rr.line, i.min(rr.end.saturating_sub(1)).max(rr.start), on_text))
    }

    /// The URL covering char `ch` of line `line`, if any.
    fn link_at(&self, line: usize, ch: usize) -> Option<String> {
        let l = self.view.lines.get(line)?;
        l.links.iter().find(|&&(s, e, _)| s <= ch && ch < e).map(|(_, _, url)| url.clone())
    }

    /// The text between two points, both included, with the answer's own line breaks.
    fn text_between(&self, (a, b): ((usize, usize), (usize, usize))) -> String {
        let mut out = vec![];
        for line in a.0..=b.0.min(self.view.lines.len().saturating_sub(1)) {
            let chars = &self.view.lines[line].chars;
            let from = if line == a.0 { a.1 } else { 0 }.min(chars.len());
            let to = if line == b.0 { b.1 + 1 } else { chars.len() }.min(chars.len());
            out.push(chars[from..to.max(from)].iter().collect::<String>());
        }
        out.join("\n")
    }

    /// The pane's text as unwrapped lines, each with the block it belongs to. Answers are
    /// markdown; `width` is for rules.
    fn lines(&self, live: bool, sources: bool, width: usize, spacious: bool) -> Vec<(MdLine, Option<usize>)> {
        let dim = Style::new().fg(Color::DarkGray);
        let md = self.theme.markdown();
        let mut all = vec![];
        for (bi, b) in self.blocks.iter().enumerate() {
            let mut out: Vec<MdLine> = vec![];
            let t = match b {
                Entry::Note(n) => {
                    all.push((MdLine::plain(n, dim), None));
                    all.push((MdLine::default(), None));
                    continue;
                }
                Entry::Turn(t) => t,
            };
            let q = question_style(&self.theme);
            for (i, l) in t.question.lines().enumerate() {
                out.push(MdLine::plain(format!("{} {l}", if i == 0 { "›" } else { " " }), q));
            }
            if spacious {
                out.push(MdLine::default());
            }
            let done = !matches!(t.state, TurnState::Answering);
            if (live || done) && !t.text.trim().is_empty() {
                out.extend(markdown::render(t.text.trim_start_matches('\n'), &md, width));
            } else if !done {
                out.push(MdLine::plain("…", dim));
            }
            match &t.state {
                TurnState::Answering => {}
                TurnState::Done { related, sources: src } => {
                    if sources && let Some(s) = src {
                        out.push(MdLine::default());
                        out.extend(s.lines().map(|l| MdLine::plain(l, dim)));
                    }
                    if !related.is_empty() {
                        out.push(MdLine::plain(format!("相关问题: {}", related.join(" · ")), dim));
                    }
                }
                TurnState::Failed(e) => out.push(MdLine::plain(format!("error: {e}"), Style::new().fg(Color::Red))),
                TurnState::Stopped => out.push(MdLine::plain("(stopped)", dim)),
            }
            if bi + 1 < self.blocks.len() {
                out.push(MdLine::default());
            }
            all.extend(out.into_iter().map(|l| (l, Some(bi))));
        }
        all
    }
}

/// The user's question: bold, in the theme's question color on a band across the column,
/// so it stands apart from the answer in the terminal's own colors below it. Without
/// colors the band is reverse video.
fn question_style(t: &Theme) -> Style {
    if t.color {
        Style::new().fg(t.question).bg(t.question_bg).add_modifier(Modifier::BOLD)
    } else {
        Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
    }
}

/// Whether `style` paints a band (its own background) behind the text.
fn is_band(style: Style) -> bool {
    style.bg.is_some() || style.add_modifier.contains(Modifier::REVERSED)
}

/// Splits `s` into lines of at most `width` columns. Breaks anywhere in CJK text, and at
/// the last space before an ASCII word that would not fit.
///
/// ratatui's own wrapper can return a line one column too wide when CJK text and spaces
/// mix; the last wide char then covers the column border and diff redraws leave it broken.
#[cfg(test)]
fn wrap(s: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    wrap_ranges(&chars, width).into_iter().map(|(a, b)| chars[a..b].iter().collect()).collect()
}

/// [`wrap`] as char ranges `start..end` of `chars`, one per row. A space where a row
/// breaks belongs to no row.
fn wrap_ranges(chars: &[char], width: usize) -> Vec<(usize, usize)> {
    let w = |c: char| c.width().unwrap_or(0);
    let mut rows = vec![];
    let (mut start, mut used, mut i) = (0, 0, 0);
    while i < chars.len() {
        let c = chars[i];
        if used + w(c) > width && i > start {
            let cut = if c.is_whitespace() {
                None
            } else {
                (start + 1..i).rev().find(|&j| chars[j] == ' ').filter(|&j| chars[j + 1..i].iter().all(char::is_ascii_graphic))
            };
            match cut {
                Some(j) => {
                    rows.push((start, j));
                    start = j + 1;
                    used = chars[start..i].iter().map(|&c| w(c)).sum();
                }
                None => {
                    rows.push((start, i));
                    start = i;
                    used = 0;
                }
            }
            if c == ' ' && start == i {
                start = i + 1;
                i += 1;
                continue;
            }
        }
        used += w(c);
        i += 1;
    }
    rows.push((start, chars.len().max(start)));
    rows
}

/// Char ranges of the `http://` and `https://` URLs in `chars`. A URL ends at whitespace,
/// a non-ASCII char or `<>"|`; trailing punctuation and unbalanced `)` `]` are left out.
fn find_links(chars: &[char]) -> Vec<(usize, usize)> {
    let starts = |i: usize, p: &str| p.chars().enumerate().all(|(k, c)| chars.get(i + k) == Some(&c));
    let url_char = |c: char| c.is_ascii_graphic() && !"<>\"`{}|\\^".contains(c);
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        let prefix = if starts(i, "https://") { 8 } else if starts(i, "http://") { 7 } else { 0 };
        if prefix == 0 {
            i += 1;
            continue;
        }
        let mut e = i;
        while e < chars.len() && url_char(chars[e]) {
            e += 1;
        }
        loop {
            let count = |c: char| chars[i..e].iter().filter(|&&x| x == c).count();
            match chars[e - 1] {
                '.' | ',' | ';' | ':' | '!' | '?' | '*' | '\'' => e -= 1,
                ')' if count('(') < count(')') => e -= 1,
                ']' if count('[') < count(']') => e -= 1,
                _ => break,
            }
            if e <= i + prefix {
                break;
            }
        }
        if e > i + prefix {
            out.push((i, e));
        }
        i = e.max(i + 1);
    }
    out
}

/// One screen row, with links underlined and the selection reversed.
/// A line with a background (the question) is padded to `width`, so the band spans the
/// column.
fn render_row(l: &ViewLine, r: &Row, sel: Option<((usize, usize), (usize, usize))>, width: usize) -> Line<'static> {
    let sel = sel.and_then(|(a, b)| {
        (a.0 <= r.line && r.line <= b.0).then(|| {
            let from = if r.line == a.0 { a.1 } else { 0 };
            let to = if r.line == b.0 { b.1 + 1 } else { usize::MAX };
            (from, to)
        })
    });
    let mut cuts = vec![r.start, r.end];
    let ranges = l.links.iter().map(|&(s, e, _)| (s, e)).chain(l.spans.iter().map(|&(s, e, _)| (s, e)));
    for (s, e) in ranges.chain(sel) {
        cuts.extend([s, e].into_iter().filter(|&x| r.start < x && x < r.end));
    }
    cuts.sort_unstable();
    cuts.dedup();
    let link = Style::new().fg(Color::LightBlue).add_modifier(Modifier::UNDERLINED);
    let mut spans: Vec<Span> = cuts
        .windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let mut style = l.style;
            for &(_, _, st) in l.spans.iter().filter(|&&(s, e, _)| s <= a && b <= e) {
                style = style.patch(st);
            }
            if l.links.iter().any(|&(s, e, _)| s <= a && b <= e) {
                style = style.patch(link);
            }
            if sel.is_some_and(|(s, e)| s <= a && b <= e) {
                // Selected text flips reverse video, so it shows on a band too.
                style = if style.add_modifier.contains(Modifier::REVERSED) {
                    style.remove_modifier(Modifier::REVERSED).add_modifier(Modifier::UNDERLINED)
                } else {
                    style.add_modifier(Modifier::REVERSED)
                };
            }
            Span::styled(l.chars[a..b].iter().collect::<String>(), style)
        })
        .collect();
    if is_band(l.style) {
        let used: usize = l.chars[r.start..r.end].iter().map(|c| c.width().unwrap_or(0)).sum();
        spans.push(Span::styled(" ".repeat(width.saturating_sub(used)), l.style));
    }
    Line::from(spans)
}

/// Puts `text` on the system clipboard: pbcopy on macOS, wl-copy / xclip / xsel elsewhere,
/// and the OSC 52 escape (which most terminals turn into a clipboard write) as a fallback.
fn copy_to_clipboard(text: &str) -> Result<()> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let tools: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])]
    };
    for (cmd, args) in tools {
        let Ok(mut child) =
            Command::new(cmd).args(*args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        if child.wait().is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(text);
    let mut out = stdout();
    write!(out, "\x1b]52;c;{b64}\x07")?;
    out.flush()?;
    Ok(())
}

/// Opens an http(s) URL in the default browser.
fn open_url(url: &str) -> Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        anyhow::bail!("not a web link");
    }
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(opener)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(())
}

/// A text field with readline (emacs-mode) keys; the text may span several lines.
/// `cursor` counts chars.
#[derive(Default)]
struct Input {
    text: String,
    cursor: usize,
    /// The last text cut by Ctrl-W/U/K or Alt-D/Backspace, for Ctrl-Y.
    killed: String,
    /// The questions sent, oldest first, for ↑ ↓.
    history: Vec<String>,
    /// While going through `history`: the entry shown, and the text that was in the box
    /// before, which ↓ past the newest entry brings back.
    recall: Option<(usize, String)>,
}

impl Input {
    fn byte(&self, i: usize) -> usize {
        self.text.char_indices().nth(i).map_or(self.text.len(), |(b, _)| b)
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn insert_str(&mut self, s: &str) {
        let at = self.byte(self.cursor);
        self.text.insert_str(at, s);
        self.cursor += s.chars().count();
    }

    /// Clears the text after a submit; the kill buffer stays for Ctrl-Y.
    fn take(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.text)
    }

    /// Adds a sent question to the history, unless it repeats the last one, and stops
    /// going through the history.
    fn remember(&mut self, q: &str) {
        if self.history.last().map(String::as_str) != Some(q) {
            self.history.push(q.to_string());
        }
        self.recall = None;
    }

    /// Shows the question sent before the one shown; false if there is none.
    fn older(&mut self) -> bool {
        let i = self.recall.as_ref().map_or(self.history.len(), |r| r.0);
        if i == 0 {
            return false;
        }
        let draft = self.recall.take().map_or_else(|| self.text.clone(), |r| r.1);
        self.show(self.history[i - 1].clone());
        self.recall = Some((i - 1, draft));
        true
    }

    /// Shows the question sent after the one shown, or past the newest one the text that
    /// was in the box before; false when not going through the history.
    fn newer(&mut self) -> bool {
        let Some((i, draft)) = self.recall.take() else { return false };
        match self.history.get(i + 1) {
            Some(q) => {
                self.show(q.clone());
                self.recall = Some((i + 1, draft));
            }
            None => self.show(draft),
        }
        true
    }

    /// Replaces the text, with the cursor at its end.
    fn show(&mut self, text: String) {
        self.cursor = text.chars().count();
        self.text = text;
    }

    /// Removes chars `from..to` and returns them.
    fn cut(&mut self, from: usize, to: usize) -> String {
        let (a, b) = (self.byte(from), self.byte(to));
        let out: String = self.text.drain(a..b).collect();
        self.cursor = from;
        out
    }

    /// Like [`Input::cut`], keeping the text for Ctrl-Y.
    fn kill(&mut self, from: usize, to: usize) {
        if from < to {
            self.killed = self.cut(from, to);
        }
    }

    /// Start of the word before the cursor. `word` says which chars make up a word.
    fn word_back(&self, word: fn(char) -> bool) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor;
        while i > 0 && !word(chars[i - 1]) {
            i -= 1;
        }
        while i > 0 && word(chars[i - 1]) {
            i -= 1;
        }
        i
    }

    /// End of the word after the cursor.
    fn word_forward(&self, word: fn(char) -> bool) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor;
        while i < chars.len() && !word(chars[i]) {
            i += 1;
        }
        while i < chars.len() && word(chars[i]) {
            i += 1;
        }
        i
    }

    fn key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        // Ctrl-W stops at whitespace, like bash's unix-word-rubout; the Alt keys stop at
        // punctuation too. A run of CJK chars counts as one word.
        let blank_word: fn(char) -> bool = |c| !c.is_whitespace();
        let alnum_word: fn(char) -> bool = char::is_alphanumeric;
        let len = self.len();
        match k.code {
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(),
            KeyCode::Char('e') if ctrl => self.cursor = self.line_end(),
            KeyCode::Char('b') if ctrl => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Char('f') if ctrl => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Char('w') if ctrl => self.kill(self.word_back(blank_word), self.cursor),
            KeyCode::Char('u') if ctrl => self.kill(self.line_start(), self.cursor),
            // At the end of a line Ctrl-K joins the next one, as in emacs.
            KeyCode::Char('k') if ctrl => {
                let end = self.line_end();
                self.kill(self.cursor, if end == self.cursor { (end + 1).min(len) } else { end });
            }
            KeyCode::Char('y') if ctrl => {
                let s = self.killed.clone();
                self.insert_str(&s);
            }
            KeyCode::Char('h') if ctrl => self.backspace(),
            KeyCode::Char('d') if ctrl && self.cursor < len => {
                self.cut(self.cursor, self.cursor + 1);
            }
            KeyCode::Char('t') if ctrl && self.cursor > 0 && len >= 2 => {
                // Swap the two chars before the cursor (at the end) or around it.
                let at = if self.cursor == len { self.cursor - 1 } else { self.cursor };
                let c = self.cut(at - 1, at);
                self.cursor = at;
                self.insert_str(&c);
            }
            KeyCode::Char('b') if alt => self.cursor = self.word_back(alnum_word),
            KeyCode::Char('f') if alt => self.cursor = self.word_forward(alnum_word),
            KeyCode::Char('d') if alt => self.kill(self.cursor, self.word_forward(alnum_word)),
            KeyCode::Backspace if alt || ctrl => self.kill(self.word_back(alnum_word), self.cursor),
            KeyCode::Left if alt || ctrl => self.cursor = self.word_back(alnum_word),
            KeyCode::Right if alt || ctrl => self.cursor = self.word_forward(alnum_word),
            KeyCode::Char(_) if ctrl || alt => {}
            KeyCode::Char(c) => self.insert_str(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete if self.cursor < len => {
                self.cut(self.cursor, self.cursor + 1);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            _ => {}
        }
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cut(self.cursor - 1, self.cursor);
        }
    }

    /// Start of the line the cursor is on.
    fn line_start(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        (0..self.cursor).rev().find(|&i| chars[i] == '\n').map_or(0, |i| i + 1)
    }

    /// End of the line the cursor is on, before its newline.
    fn line_end(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        (self.cursor..chars.len()).find(|&i| chars[i] == '\n').unwrap_or(chars.len())
    }

    /// Moves to the same column of the line above; false on the first line.
    fn line_up(&mut self) -> bool {
        let start = self.line_start();
        if start == 0 {
            return false;
        }
        let col = self.cursor - start;
        self.cursor = start - 1;
        let prev = self.line_start();
        self.cursor = (prev + col).min(start - 1);
        true
    }

    /// Moves to the same column of the line below; false on the last line.
    fn line_down(&mut self) -> bool {
        let end = self.line_end();
        if end == self.len() {
            return false;
        }
        let col = self.cursor - self.line_start();
        self.cursor = end + 1;
        self.cursor = (end + 1 + col).min(self.line_end());
        true
    }

    /// The text as screen rows of at most `width - 1` columns, which keeps a column free
    /// for the cursor: char ranges `start..end`, cut at newlines and anywhere in a line.
    fn rows(&self, width: u16) -> Vec<(usize, usize)> {
        let width = usize::from(width.max(2)) - 1;
        let (mut rows, mut start, mut used) = (vec![], 0, 0);
        for (i, c) in self.text.chars().enumerate() {
            if c == '\n' {
                rows.push((start, i));
                (start, used) = (i + 1, 0);
                continue;
            }
            let w = c.width().unwrap_or(0);
            if used + w > width && i > start {
                rows.push((start, i));
                (start, used) = (i, 0);
            }
            used += w;
        }
        rows.push((start, self.len()));
        rows
    }

    /// The rows that fit in `width` x `height` with the cursor's row in view, and the
    /// cursor's (column, row) within them.
    fn view(&self, width: u16, height: u16) -> (Vec<String>, (u16, u16)) {
        let rows = self.rows(width);
        let chars: Vec<char> = self.text.chars().collect();
        // The cursor is on the last row that starts at or before it; at a row's end it
        // stays there unless the next row starts on the same spot (a cut inside a line).
        let at = rows.iter().rposition(|&(s, _)| s <= self.cursor).unwrap_or(0);
        let x: usize = chars[rows[at].0..self.cursor].iter().map(|c| c.width().unwrap_or(0)).sum();
        let height = usize::from(height.max(1));
        let top = (at + 1).saturating_sub(height);
        let shown = rows[top..].iter().take(height).map(|&(s, e)| chars[s..e].iter().collect()).collect();
        let cursor = (u16::try_from(x).unwrap_or(0), u16::try_from(at - top).unwrap_or(0));
        (shown, cursor)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use anyhow::anyhow;
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        let buf = t.backend().buffer();
        let row = |y| {
            let (mut line, mut x) = (String::new(), 0);
            while x < w {
                let sym = buf[(x, y)].symbol();
                line.push_str(sym);
                // A wide char covers the next cell too.
                x += sym.chars().map(|c| c.width().unwrap_or(0)).sum::<usize>().max(1) as u16;
            }
            line.trim_end().to_string()
        };
        (0..h).map(row).collect::<Vec<_>>().join("\n")
    }

    fn key(code: KeyCode) -> Event {
        Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn wide_panes_separate_questions_and_keep_link_targets_aligned() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        app.begin("问题");
        app.delta(Channel::Qq, "[文档](https://example.org)");
        let s = screen(&mut app, 140, 24);
        let rows: Vec<_> = s.lines().collect();
        assert!(rows[1].starts_with("│    › 问题"));
        assert_eq!(rows[2].trim_matches('│').trim(), "");
        assert!(rows[3].starts_with("│    文档"));
        app.handle(mouse(MouseEventKind::Down(MouseButton::Left), 5, 3));
        assert_eq!(app.handle(mouse(MouseEventKind::Up(MouseButton::Left), 5, 3)), Action::Open("https://example.org".into()));
        let s = screen(&mut app, 28, 10);
        assert!(s.lines().nth(2).unwrap().starts_with("│文档"));
    }

    #[test]
    fn questions_sit_on_a_band_across_the_column() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        app.begin("一个很长很长很长很长的问题");
        app.delta(Channel::Qq, "回答");
        let mut t = Terminal::new(TestBackend::new(20, 10)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        let buf = t.backend().buffer();
        // Both rows of the wrapped question, from the left border to the right one (the
        // second row is padded), but not the answer. The cell after a wide char keeps no
        // style of its own, so check lead cells and padding.
        for (x, y) in [(1, 1), (2, 1), (3, 1), (1, 2), (11, 2), (18, 2)] {
            assert_eq!(buf[(x, y)].bg, Theme::default().question_bg, "({x}, {y})");
            assert_eq!(buf[(x, y)].fg, Theme::default().question, "({x}, {y})");
        }
        for x in [1, 5, 18] {
            assert_ne!(buf[(x, 3)].bg, Theme::default().question_bg, "answer x={x}");
        }
        assert_eq!(buf[(19, 1)].symbol(), "│");
        assert_eq!(buf[(1, 3)].symbol(), "回");
    }

    #[test]
    fn without_colors_questions_and_the_focused_name_use_reverse_video() {
        let mut app = App::new(&[Channel::Qq, Channel::Metaso], true, false, Theme::default());
        app.panes.iter_mut().for_each(|p| p.theme.color = false);
        app.begin("问题");
        app.delta(Channel::Qq, "回答");
        let mut t = Terminal::new(TestBackend::new(40, 10)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        let buf = t.backend().buffer();
        let rev = |x: u16, y: u16| buf[(x, y)].modifier.contains(Modifier::REVERSED);
        assert!(rev(2, 0) && !rev(22, 0), "the focused name only");
        assert!(rev(1, 1) && rev(18, 1), "the question band spans the column");
        assert!(!rev(1, 2), "not the answer");
    }

    #[test]
    fn focused_column_name_is_highlighted() {
        let mut app = App::new(&[Channel::Qq, Channel::Metaso], true, false, Theme::default());
        // A tab: the accent color in reverse video.
        let tab = |app: &mut App, needle: &str| {
            let mut t = Terminal::new(TestBackend::new(60, 8)).unwrap();
            t.draw(|f| app.draw(f)).unwrap();
            let buf = t.backend().buffer();
            let x = (0..60).find(|&x| buf[(x, 0)].symbol() == needle).unwrap();
            buf[(x, 0)].fg == Color::Blue && buf[(x, 0)].modifier.contains(Modifier::REVERSED)
        };
        assert!(tab(&mut app, "元") && !tab(&mut app, "秘"));
        let s = screen(&mut app, 60, 8);
        assert!(s.starts_with("╭ 元宝") && s.contains("╮┌ 秘塔"), "rounded border on the focused column: {s}");
        app.handle(key(KeyCode::Tab));
        assert!(!tab(&mut app, "元") && tab(&mut app, "秘"));
    }

    fn ctrl(c: char) -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
    }

    #[test]
    fn theme_comes_from_the_config_and_no_color() {
        let cfg = |s: &str| toml::from_str::<crate::config::ThemeConfig>(s).unwrap();
        assert_eq!(Theme::from_config(&cfg(""), None).unwrap(), Theme::default());
        assert!(!Theme::from_config(&cfg(""), Some("1")).unwrap().color);
        assert!(Theme::from_config(&cfg(""), Some("")).unwrap().color, "an empty NO_COLOR does not count");
        assert!(Theme::from_config(&cfg("color = \"always\""), Some("1")).unwrap().color);
        assert!(!Theme::from_config(&cfg("color = \"never\""), None).unwrap().color);
        let t = Theme::from_config(&cfg("question = \"light-green\"\nquestion_bg = \"#202830\"\naccent = \"33\""), None).unwrap();
        assert_eq!((t.question, t.question_bg, t.accent), (Color::LightGreen, Color::Rgb(0x20, 0x28, 0x30), Color::Indexed(33)));
        assert_eq!(Theme::from_config(&cfg("code_theme = \"none\""), None).unwrap().code_theme, None);
        let t = Theme::from_config(&cfg("code_theme = \"InspiredGitHub\""), None).unwrap();
        assert_eq!(t.code_theme, Some("InspiredGitHub"));
        let dark = Theme::from_config(&cfg("code_theme = 'base16-ocean.dark'"), None).unwrap();
        assert_eq!((dark.code, dark.code_bg), (Color::Indexed(252), Color::Indexed(235)));
        let e = Theme::from_config(&cfg("code_theme = \"monokai\""), None).unwrap_err().to_string();
        assert!(e.starts_with("[theme] code_theme: unknown theme \"monokai\"; use \"none\" or one of: ") && e.contains("Solarized (dark)"), "{e}");
        let e = Theme::from_config(&cfg("accent = \"blu\""), None).unwrap_err();
        assert_eq!(e.to_string(), "[theme] accent: unknown color \"blu\"");
        assert!(toml::from_str::<crate::config::ThemeConfig>("colour = \"never\"").is_err());
    }

    #[test]
    fn columns_stream_side_by_side() {
        let mut app = App::new(&[Channel::Qq, Channel::Kagi], true, false, Theme::default());
        app.begin("1+1");
        app.delta(Channel::Qq, "等于");
        app.delta(Channel::Kagi, "two");
        let s = screen(&mut app, 60, 10);
        let row = s.lines().find(|l| l.contains("等于")).unwrap();
        assert!(row.contains("two"), "{s}");
        assert!(s.contains("元宝 …") && s.contains("Kagi …"), "{s}");

        app.answer(Channel::Qq, Ok(Answer { text: "等于 2".into(), related: vec!["为什么".into()], sources: None }));
        app.answer(Channel::Kagi, Err(anyhow!("boom")));
        app.end();
        let s = screen(&mut app, 60, 10);
        assert!(s.contains("元宝 ✓") && s.contains("Kagi ✗"), "{s}");
        assert!(s.contains("等于 2") && s.contains("相关问题: 为什么") && s.contains("error: boom"), "{s}");
    }

    #[test]
    fn titles_show_first_text_and_total_time() {
        assert_eq!(secs(Duration::from_millis(3240)), "3.2s");
        assert_eq!(secs(Duration::from_secs(65)), "1m05s");
        let mut app = App::new(&[Channel::Qq, Channel::Metaso], true, false, Theme::default());
        app.begin("q");
        let s = screen(&mut app, 80, 8);
        assert!(s.contains("元宝 … total 0.") && !s.contains("first "), "{s}");
        app.delta(Channel::Qq, "\n");
        assert!(!screen(&mut app, 80, 8).contains("first "), "blank text is not the first text");
        app.delta(Channel::Qq, "hi");
        assert!(screen(&mut app, 80, 8).contains("元宝 … first 0."));
        app.answer(Channel::Qq, Ok(Answer { text: "hi".into(), ..Default::default() }));
        app.end();
        let s = screen(&mut app, 80, 8);
        let first = app.panes[0]
            .blocks
            .iter()
            .find_map(|b| match b {
                Entry::Turn(t) => Some(t.timing(Instant::now())),
                _ => None,
            })
            .unwrap();
        assert!(s.contains(&format!("元宝 ✓ {first}")), "{s}");
        assert!(s.contains("秘塔 ■ total"), "a stopped channel keeps its time: {s}");
        // Times stop counting once a channel is done.
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(screen(&mut app, 80, 8), s);
    }

    #[test]
    fn text_mode_waits_for_the_answer() {
        let mut app = App::new(&[Channel::Qq], false, false, Theme::default());
        app.begin("q");
        app.delta(Channel::Qq, "partial");
        assert!(!screen(&mut app, 40, 8).contains("partial"));
        app.answer(Channel::Qq, Ok(Answer { text: "whole".into(), ..Default::default() }));
        assert!(screen(&mut app, 40, 8).contains("whole"));
    }

    #[test]
    fn stop_marks_unfinished_channels() {
        let mut app = App::new(&[Channel::Qq, Channel::Kagi], true, false, Theme::default());
        app.begin("q");
        app.answer(Channel::Qq, Ok(Answer { text: "a".into(), ..Default::default() }));
        assert_eq!(app.handle(ctrl('c')), Action::Stop);
        app.end();
        // Late answers after a stop are ignored.
        app.answer(Channel::Kagi, Ok(Answer { text: "late".into(), ..Default::default() }));
        let s = screen(&mut app, 60, 8);
        assert!(s.contains("(stopped)") && !s.contains("late"), "{s}");
        assert_eq!(app.handle(ctrl('c')), Action::Quit);
    }

    #[test]
    fn enter_submits_only_when_idle() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        for c in "你好".chars() {
            app.handle(key(KeyCode::Char(c)));
        }
        app.begin("earlier");
        assert_eq!(app.handle(key(KeyCode::Enter)), Action::None);
        assert!(app.notice.is_some());
        app.end();
        assert_eq!(app.handle(key(KeyCode::Enter)), Action::Submit("你好".into()));
        assert!(app.input.text.is_empty());
    }

    #[test]
    fn scrolls_and_follows_the_end() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        app.begin("q");
        app.delta(Channel::Qq, &(1..=30).map(|i| format!("line{i}\n")).collect::<String>());
        let s = screen(&mut app, 30, 12);
        assert!(s.contains("line30") && !s.contains("line1\n"), "{s}");
        app.handle(key(KeyCode::PageUp));
        app.handle(key(KeyCode::PageUp));
        app.handle(key(KeyCode::PageUp));
        let s = screen(&mut app, 30, 12);
        assert!(!s.contains("line30"), "{s}");
        // New text does not move a pane the user scrolled up.
        app.delta(Channel::Qq, "line31\n");
        assert!(!screen(&mut app, 30, 12).contains("line31"));
        for _ in 0..10 {
            app.handle(key(KeyCode::PageDown));
        }
        app.delta(Channel::Qq, "line32\n");
        assert!(screen(&mut app, 30, 12).contains("line32"));
    }

    #[test]
    fn wheel_scrolls_the_column_under_the_pointer() {
        let mut app = App::new(&[Channel::Qq, Channel::Metaso], true, false, Theme::default());
        app.begin("q");
        let long: String = (1..=40).map(|i| format!("line{i}\n")).collect();
        app.delta(Channel::Qq, &long);
        app.delta(Channel::Metaso, &long);
        screen(&mut app, 60, 14);
        let mouse = |kind, column| Event::Mouse(MouseEvent { kind, column, row: 5, modifiers: KeyModifiers::NONE });
        // The right column is not focused, but the wheel over it scrolls it.
        app.handle(mouse(MouseEventKind::ScrollUp, 45));
        assert_eq!(app.focus, 0);
        assert!(app.panes[0].scroll.is_none(), "left column still follows the end");
        assert_eq!(app.panes[1].scroll, Some(app.panes[1].max_scroll - 3));
        app.handle(mouse(MouseEventKind::ScrollDown, 45));
        assert!(app.panes[1].scroll.is_none(), "back at the end, following again");
        app.handle(mouse(MouseEventKind::ScrollUp, 5));
        assert!(app.panes[0].scroll.is_some());
        // A click focuses the column; the wheel over the input box does nothing.
        app.handle(mouse(MouseEventKind::Down(MouseButton::Left), 45));
        assert_eq!(app.focus, 1);
        let before = app.panes[1].scroll;
        app.handle(Event::Mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: 45, row: 12, modifiers: KeyModifiers::NONE }));
        assert_eq!(app.panes[1].scroll, before);
    }

    #[test]
    fn input_has_readline_keys() {
        let k = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let c = |ch| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
        let m = |ch| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::ALT);
        let mut i = Input::default();
        i.insert_str("ask foo.bar  元宝搜索");
        i.key(c('w'));
        assert_eq!(i.text, "ask foo.bar  ");
        i.key(c('w'));
        assert_eq!(i.text, "ask ", "Ctrl-W stops only at whitespace");
        i.key(c('y'));
        assert_eq!(i.text, "ask foo.bar  ");
        i.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT));
        assert_eq!(i.text, "ask foo.", "Alt-Backspace stops at punctuation");
        i.key(c('a'));
        assert_eq!(i.cursor, 0);
        i.key(m('f'));
        assert_eq!(i.cursor, 3);
        i.key(c('k'));
        assert_eq!((i.text.as_str(), i.killed.as_str()), ("ask", " foo."));
        i.key(c('e'));
        assert_eq!(i.cursor, 3);
        i.key(c('b'));
        i.key(c('u'));
        assert_eq!((i.text.as_str(), i.cursor), ("k", 0), "Ctrl-U cuts only before the cursor");
        i.key(c('d'));
        assert_eq!(i.text, "");
        i.insert_str("ab");
        i.key(c('t'));
        assert_eq!(i.text, "ba");
        i.key(c('h'));
        assert_eq!(i.text, "b");
        i.key(k(KeyCode::Home));
        i.key(m('d'));
        assert_eq!(i.text, "");
    }

    #[test]
    fn ctrl_d_quits_only_on_an_empty_line() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        app.input.insert_str("ab");
        app.input.cursor = 0;
        assert_eq!(app.handle(ctrl('d')), Action::None);
        assert_eq!(app.input.text, "b");
        app.handle(ctrl('d'));
        assert_eq!(app.handle(ctrl('d')), Action::Quit);
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
        Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })
    }

    /// The screen cell of char `ch` of the first row showing `needle`.
    fn cell_of(app: &App, pane: usize, needle: &str) -> (u16, u16) {
        let p = &app.panes[pane];
        let top = p.top();
        for (k, r) in p.view.rows.iter().enumerate().skip(top) {
            let text: String = p.view.lines[r.line].chars[r.start..r.end].iter().collect();
            if let Some(b) = text.find(needle) {
                let x: usize = text[..b].chars().map(|c| c.width().unwrap_or(0)).sum();
                return (p.view.inner.x + x as u16, p.view.inner.y + (k - top) as u16);
            }
        }
        panic!("{needle} not on screen")
    }

    #[test]
    fn finds_links_in_answers() {
        let links = |s: &str| {
            let c: Vec<char> = s.chars().collect();
            find_links(&c).into_iter().map(|(a, b)| c[a..b].iter().collect::<String>()).collect::<Vec<_>>()
        };
        assert_eq!(links("- 5nd: https://www.5nd.com/ting/6862.html [citation:3]"), ["https://www.5nd.com/ting/6862.html"]);
        assert_eq!(links("QQ: http://y.qq.com/n/ryqq_v2/album/001PdxJf2nqjIX【turn1search2】"), ["http://y.qq.com/n/ryqq_v2/album/001PdxJf2nqjIX"]);
        assert_eq!(links("[a](https://a.cn/x_(1)) and **https://b.cn/y**."), ["https://a.cn/x_(1)", "https://b.cn/y"]);
        assert_eq!(links("see https://kuwo.cn/p/1 | 免登录"), ["https://kuwo.cn/p/1"]);
        assert!(links("tools://web_search:1#6 and https:// alone").is_empty());
    }

    #[test]
    fn answers_draw_as_markdown() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        app.begin("q");
        app.delta(Channel::Qq, "## 快排\n用 **分治**，见 [文档](https://doc.rust-lang.org/std/)。\n```rust\nfn f() {}\n```");
        let mut t = Terminal::new(TestBackend::new(30, 12)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        let s = screen(&mut app, 30, 12);
        for want in ["│快排", "│用 分治，见 文档。", "│rust", "│fn f() {}"] {
            assert!(s.contains(want), "{want}: {s}");
        }
        assert!(!s.contains("**") && !s.contains("```") && !s.contains("##"), "{s}");
        let buf = t.backend().buffer();
        assert_eq!(buf[(1, 2)].fg, Color::Blue, "heading");
        assert!(buf[(4, 3)].modifier.contains(Modifier::BOLD), "bold");
        // The code band reaches the right border.
        assert_eq!(buf[(1, 5)].bg, Theme::default().code_bg);
        assert_eq!(buf[(28, 5)].bg, Theme::default().code_bg);
        // The link text opens the link's URL.
        let (x, y) = cell_of(&app, 0, "文档");
        app.handle(mouse(MouseEventKind::Down(MouseButton::Left), x, y));
        let got = app.handle(mouse(MouseEventKind::Up(MouseButton::Left), x, y));
        assert_eq!(got, Action::Open("https://doc.rust-lang.org/std/".into()));
    }

    #[test]
    fn clicking_any_row_of_a_wrapped_link_opens_all_of_it() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        app.begin("q");
        let url = "https://music.apple.com/cn/album/1756892005";
        app.delta(Channel::Qq, &format!("专辑页：{url}【turn1search6】"));
        screen(&mut app, 24, 12);
        // The link wraps; click the first cell of the last row it covers.
        let p = &app.panes[0];
        let (link_line, (ls, le)) =
            p.view.lines.iter().enumerate().find_map(|(i, l)| l.links.first().map(|&(s, e, _)| (i, (s, e)))).unwrap();
        let rows: Vec<usize> = (0..p.view.rows.len())
            .filter(|&k| p.view.rows[k].line == link_line && p.view.rows[k].start < le && ls < p.view.rows[k].end)
            .collect();
        assert!(rows.len() >= 2, "the link should wrap");
        let last = *rows.last().unwrap();
        let (x, y) = (p.view.inner.x, p.view.inner.y + (last - p.top()) as u16);
        assert_eq!(app.handle(mouse(MouseEventKind::Down(MouseButton::Left), x, y)), Action::None);
        assert_eq!(app.handle(mouse(MouseEventKind::Up(MouseButton::Left), x, y)), Action::Open(url.into()));
        // Plain text opens nothing.
        let (x, y) = cell_of(&app, 0, "专辑");
        std::thread::sleep(DOUBLE_CLICK);
        app.handle(mouse(MouseEventKind::Down(MouseButton::Left), x, y));
        assert_eq!(app.handle(mouse(MouseEventKind::Up(MouseButton::Left), x, y)), Action::None);
    }

    #[test]
    fn dragging_copies_with_the_answers_own_line_breaks() {
        let mut app = App::new(&[Channel::Qq, Channel::Metaso], true, false, Theme::default());
        app.begin("q");
        app.delta(Channel::Metaso, "第一行很长很长很长很长很长很长很长\n第二行");
        screen(&mut app, 40, 14);
        let (x0, y0) = cell_of(&app, 1, "第一行");
        let (x1, y1) = cell_of(&app, 1, "第二行");
        app.handle(mouse(MouseEventKind::Down(MouseButton::Left), x0, y0));
        app.handle(mouse(MouseEventKind::Drag(MouseButton::Left), x1 + 4, y1));
        let got = app.handle(mouse(MouseEventKind::Up(MouseButton::Left), x1 + 4, y1));
        // The soft wraps of the first line are gone; the real break stays.
        assert_eq!(got, Action::Copy("第一行很长很长很长很长很长很长很长\n第二行".into()));
        let s = screen(&mut app, 40, 14);
        assert!(s.contains("第二行"), "{s}");
        assert!(app.sel.is_some(), "the highlight stays after copying");
        app.handle(key(KeyCode::Char('x')));
        assert!(app.sel.is_none());
    }

    #[test]
    fn double_click_copies_the_whole_answer() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        app.begin("q");
        app.delta(Channel::Qq, "答案第一段\n\n答案第二段");
        app.answer(Channel::Qq, Ok(Answer { text: "答案第一段\n\n答案第二段".into(), ..Default::default() }));
        app.end();
        screen(&mut app, 40, 12);
        let (x, y) = cell_of(&app, 0, "第二段");
        for _ in 0..1 {
            app.handle(mouse(MouseEventKind::Down(MouseButton::Left), x, y));
            assert_eq!(app.handle(mouse(MouseEventKind::Up(MouseButton::Left), x, y)), Action::None);
        }
        app.handle(mouse(MouseEventKind::Down(MouseButton::Left), x, y));
        let got = app.handle(mouse(MouseEventKind::Up(MouseButton::Left), x, y));
        assert_eq!(got, Action::Copy("答案第一段\n\n答案第二段".into()));
    }

    #[test]
    fn single_column_mode_shows_and_asks_one_channel() {
        let mut app = App::new(&[Channel::Qq, Channel::Metaso, Channel::Kimi], true, false, Theme::default());
        app.begin("q1");
        app.end();
        app.handle(key(KeyCode::Tab));
        assert_eq!(app.handle(ctrl('o')), Action::None);
        assert_eq!(app.solo_channel(), Some(Channel::Metaso));
        let s = screen(&mut app, 60, 10);
        assert!(s.contains("秘塔") && !s.contains("元宝") && !s.contains("Kimi"), "{s}");
        assert!(s.lines().next().unwrap().starts_with("╭ 秘塔") && s.lines().next().unwrap().ends_with('╮'), "full width: {s}");
        assert!(s.contains("ask 秘塔 only"), "{s}");
        // Only the shown channel gets the next question.
        app.begin("q2");
        let turns = |p: &Pane| p.blocks.iter().filter(|b| matches!(b, Entry::Turn(_))).count();
        assert_eq!(app.panes.iter().map(turns).collect::<Vec<_>>(), [1, 2, 1]);
        app.end();
        // Tab moves to the next channel; Ctrl-O shows them all again.
        app.handle(key(KeyCode::Tab));
        assert_eq!(app.solo_channel(), Some(Channel::Kimi));
        app.handle(ctrl('o'));
        assert_eq!(app.solo_channel(), None);
        let s = screen(&mut app, 60, 10);
        assert!(s.contains("元宝") && s.contains("秘塔") && s.contains("Kimi"), "{s}");
        assert_eq!(app.pane_named("kimi"), Some(2));
        assert_eq!(app.pane_named("秘塔"), Some(1));
    }

    #[test]
    fn input_edits_wide_chars() {
        let mut i = Input::default();
        i.insert_str("ab元宝");
        i.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        i.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(i.text, "ab宝");
        assert_eq!(i.view(20, 1), (vec!["ab宝".to_string()], (2, 0)));
        // A narrow field wraps, and shows the cursor's row when there is room for one.
        i.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(i.view(3, 2), (vec!["ab".to_string(), "宝".to_string()], (2, 1)));
        assert_eq!(i.view(3, 1), (vec!["宝".to_string()], (2, 0)));
    }

    #[test]
    fn shift_alt_enter_and_ctrl_j_start_a_new_line() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        let typed = |app: &mut App, s: &str| s.chars().for_each(|c| _ = app.handle(key(KeyCode::Char(c))));
        typed(&mut app, "第一行");
        for m in [KeyModifiers::SHIFT, KeyModifiers::ALT] {
            assert_eq!(app.handle(Event::Key(KeyEvent::new(KeyCode::Enter, m))), Action::None);
        }
        app.handle(ctrl('j'));
        typed(&mut app, "第二行");
        assert_eq!(app.input.text, "第一行\n\n\n第二行");
        // The box grows with the text.
        let s = screen(&mut app, 30, 14);
        assert!(s.contains("│第一行") && s.contains("│第二行"), "{s}");
        // ↑ moves into the line above, keeping the column; Ctrl-A/E work on that line.
        for _ in 0..3 {
            app.handle(key(KeyCode::Up));
        }
        app.handle(ctrl('e'));
        app.handle(key(KeyCode::Char('!')));
        // On the first line, with nothing sent yet, ↑ leaves the cursor alone.
        app.handle(key(KeyCode::Up));
        app.handle(key(KeyCode::Char('?')));
        assert_eq!(app.input.text, "第一行!?\n\n\n第二行");
        // Pasted text keeps its line breaks.
        app.handle(ctrl('e'));
        app.handle(Event::Paste("\r\nA\rB".into()));
        assert_eq!(app.input.text, "第一行!?\nA\nB\n\n\n第二行");
        assert_eq!(app.handle(key(KeyCode::Enter)), Action::Submit("第一行!?\nA\nB\n\n\n第二行".into()));
        // The question shows on several lines.
        app.begin("第一行\n第二行");
        let s = screen(&mut app, 30, 14);
        assert!(s.contains("│› 第一行") && s.contains("│  第二行"), "{s}");
    }

    #[test]
    fn up_and_down_go_through_the_questions_sent() {
        let mut app = App::new(&[Channel::Qq], true, false, Theme::default());
        let typed = |app: &mut App, s: &str| s.chars().for_each(|c| _ = app.handle(key(KeyCode::Char(c))));
        for q in ["一", "二\n三", "二\n三"] {
            app.input.insert_str(q);
            app.handle(key(KeyCode::Enter));
        }
        // A repeat of the last question is kept once.
        assert_eq!(app.input.history, ["一", "二\n三"]);
        typed(&mut app, "草稿");
        app.handle(key(KeyCode::Up));
        assert_eq!((app.input.text.as_str(), app.input.cursor), ("二\n三", 3));
        // In a recalled question of several lines ↑ first moves to its line above.
        app.handle(key(KeyCode::Up));
        assert_eq!((app.input.text.as_str(), app.input.cursor), ("二\n三", 1));
        app.handle(key(KeyCode::Up));
        assert_eq!(app.input.text, "一");
        // Past the oldest ↑ stays.
        app.handle(key(KeyCode::Up));
        assert_eq!(app.input.text, "一");
        app.handle(key(KeyCode::Down));
        assert_eq!(app.input.text, "二\n三");
        // Past the newest ↓ brings back what was being written.
        app.handle(key(KeyCode::Down));
        assert_eq!((app.input.text.as_str(), app.input.cursor), ("草稿", 2));
        app.handle(key(KeyCode::Down));
        assert_eq!(app.input.text, "草稿");
        // A recalled question can be edited and sent again.
        app.handle(key(KeyCode::Up));
        app.handle(key(KeyCode::Up));
        app.handle(key(KeyCode::Up));
        typed(&mut app, "!");
        assert_eq!(app.handle(key(KeyCode::Enter)), Action::Submit("一!".into()));
        assert_eq!(app.input.history, ["一", "二\n三", "一!"]);
        app.handle(key(KeyCode::Down));
        assert_eq!(app.input.text, "");
    }

    #[test]
    fn input_moves_between_lines_and_kills_within_one() {
        let mut i = Input::default();
        i.insert_str("abcd\nxy\n123456");
        let k = |i: &mut Input, code, m| i.key(KeyEvent::new(code, m));
        assert!(i.line_up());
        assert_eq!(i.cursor, 7, "column 6 clamps to the end of `xy`");
        assert!(i.line_up());
        assert_eq!(i.cursor, 2);
        assert!(!i.line_up());
        assert!(i.line_down() && i.line_down());
        assert_eq!(i.cursor, 10);
        assert!(!i.line_down());
        k(&mut i, KeyCode::Char('k'), KeyModifiers::CONTROL);
        assert_eq!(i.text, "abcd\nxy\n12");
        i.cursor = 7;
        k(&mut i, KeyCode::Char('k'), KeyModifiers::CONTROL);
        assert_eq!(i.text, "abcd\nxy12", "Ctrl-K at a line end joins the next line");
        k(&mut i, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert_eq!(i.text, "abcd\n12", "Ctrl-U stops at the line start");
    }
    #[test]
    fn wrap_fits_width() {
        let s = "值、`let x = y`、函数传参或返回来转移。转移之后 hello world 原变量不能再被使用";
        for width in 1..40 {
            for l in wrap(s, width) {
                let w: usize = l.chars().map(|c| c.width().unwrap_or(0)).sum();
                assert!(w <= width.max(2), "{l:?} is {w} wide, max {width}");
            }
        }
        assert_eq!(wrap("ab cd", 4), ["ab", "cd"]);
        assert_eq!(wrap("元宝搜索", 5), ["元宝", "搜索"]);
    }

    /// Streams a captured answer into two columns, replays ratatui's terminal output in a
    /// terminal emulator, and checks the screen matches the buffer after every frame.
    #[test]
    fn streamed_columns_match_on_a_real_terminal() {
        use std::num::NonZeroU16;

        use ratatui::{TerminalOptions, Viewport, backend::CrosstermBackend};

        #[derive(Clone, Default)]
        struct Sink(Rc<RefCell<Vec<u8>>>);
        impl std::io::Write for Sink {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.borrow_mut().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        const ANSWER: &str = "Rust 的所有权是一套在编译期管理内存的规则，核心只有三条：每个值在同一时刻只有一个所有者；所有者离开作用域时，值会被自动释放；所有权可以通过赋值、`let x = y`、函数传参或返回来转移。转移之后原变量不能再被使用，这避免了双重释放。想保留原值，就要显式克隆，比如 `String` 的 `clone()` 会复制堆上数据，而像 `i32` 这样实现 `Copy` 的类型只是按位复制，不涉及所有权转移。\n\n借用则允许你访问一个值而不取得它的所有权，用 `&T` 表示不可变借用，`&mut T` 表示可变借用。规则很严格但很直观：同一时刻，要么只能有任意多个不可变借用，要么只能有一个可变借用，二者不能共存；并且所有借用都不能比被借用的值活得更久。这套机制让 Rust 在没有垃圾回收器的前提下，依然能在编译期挡住悬垂指针和数据竞争。\n\n生命周期是借用规则的延伸，用来告诉编译器“这个引用从";
        let (w, h) = (140, 30);
        let mut app = App::new(&[Channel::Qq, Channel::Kagi], true, false, Theme::default());
        app.clock = Some(Instant::now());
        app.begin("用五段话介绍 Rust 的所有权和借用");
        let sink = Sink::default();
        let viewport = Viewport::Fixed(Rect::new(0, 0, w, h));
        let mut term = Terminal::with_options(CrosstermBackend::new(sink.clone()), TerminalOptions { viewport }).unwrap();
        let mut vt = vt100::Parser::new(NonZeroU16::new(h).unwrap(), NonZeroU16::new(w).unwrap(), 0);
        for (i, c) in ANSWER.chars().enumerate() {
            app.delta(Channel::Qq, c.encode_utf8(&mut [0; 4]));
            if i % 7 != 0 {
                continue;
            }
            term.draw(|f| app.draw(f)).unwrap();
            vt.process(&std::mem::take(&mut *sink.0.borrow_mut()));
            let mut want = Terminal::new(TestBackend::new(w, h)).unwrap();
            want.draw(|f| app.draw(f)).unwrap();
            let buf = want.backend().buffer();
            for y in 0..h {
                for x in 0..w {
                    let got = vt.screen().cell(y, x).map(|c| c.contents()).unwrap_or_default();
                    assert_eq!(got.trim(), buf[(x, y)].symbol().trim(), "char {i}, cell ({x}, {y})");
                }
            }
        }
    }
}
