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
    KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use futures_util::StreamExt;
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use unicode_width::UnicodeWidthChar;

use crate::{Answer, Channel, Clients};

/// Lines one wheel tick scrolls.
const WHEEL_LINES: i32 = 3;

const HELP: &str = "Enter send · Tab / click switch column · wheel ↑↓ PgUp PgDn scroll · /new new conversation · Ctrl-C stop / quit";

pub async fn run(mut clients: Clients, first: Option<String>, live: bool, sources: bool) -> Result<()> {
    let app = RefCell::new(App::new(&clients.channels(), live, sources));
    let mut term = ratatui::try_init()?;
    let _ = crossterm::execute!(stdout(), EnableBracketedPaste, EnableMouseCapture);
    let r = event_loop(&mut term, &mut clients, first, &app).await;
    let _ = crossterm::execute!(stdout(), DisableBracketedPaste, DisableMouseCapture);
    ratatui::restore();
    r
}

async fn event_loop(
    term: &mut DefaultTerminal,
    clients: &mut Clients,
    first: Option<String>,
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
                _ => {
                    if ask_turn(term, &mut events, clients, &q, app).await? {
                        return Ok(());
                    }
                }
            }
        }
        term.draw(|f| app.borrow_mut().draw(f))?;
        let Some(ev) = events.next().await else { return Ok(()) };
        match app.borrow_mut().handle(ev?) {
            Action::Submit(q) => pending = Some(q),
            Action::Quit | Action::Stop => return Ok(()),
            Action::None => {}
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
    app: &RefCell<App>,
) -> Result<bool> {
    app.borrow_mut().begin(q);
    let on_delta = |ch, d: &str| app.borrow_mut().delta(ch, d);
    let mut tasks = clients.ask_each(q, &on_delta);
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
                Some(ev) => match app.borrow_mut().handle(ev?) {
                    Action::Stop => break,
                    Action::Quit => {
                        quit = true;
                        break;
                    }
                    Action::Submit(_) | Action::None => {}
                },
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
}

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
    /// `⚡1.2s ⌛3.4s`: time to the first text and total time, counting up while answering.
    fn timing(&self, now: Instant) -> String {
        let total = self.took.unwrap_or_else(|| now.saturating_duration_since(self.started));
        match self.first {
            Some(f) => format!("⚡{} ⌛{}", secs(f), secs(total)),
            None => format!("⌛{}", secs(total)),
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
    fn new(channels: &[Channel], live: bool, sources: bool) -> Self {
        let panes = channels
            .iter()
            .map(|&ch| Pane { ch, blocks: vec![], scroll: None, max_scroll: 0, height: 0, area: Rect::default() })
            .collect();
        Self { panes, focus: 0, input: Input::default(), busy: false, live, sources, notice: None, clock: None }
    }

    fn begin(&mut self, question: &str) {
        self.busy = true;
        for p in &mut self.panes {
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
                // Newlines would end the question early; keep it on one line.
                self.input.insert_str(&s.replace(['\r', '\n'], " "));
                Action::None
            }
            Event::Mouse(m) => {
                self.mouse(m);
                Action::None
            }
            _ => Action::None,
        }
    }

    /// The wheel scrolls the column under the pointer; a click focuses it.
    fn mouse(&mut self, m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        let Some(i) = self.panes.iter().position(|p| p.area.contains(at)) else { return };
        match m.kind {
            MouseEventKind::ScrollUp => self.scroll_pane(i, -WHEEL_LINES),
            MouseEventKind::ScrollDown => self.scroll_pane(i, WHEEL_LINES),
            MouseEventKind::Down(MouseButton::Left) => self.focus = i,
            _ => {}
        }
    }

    fn key(&mut self, k: KeyEvent) -> Action {
        self.notice = None;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c') if ctrl => return if self.busy { Action::Stop } else { Action::Quit },
            KeyCode::Char('d') if ctrl && self.input.text.is_empty() => return Action::Quit,
            KeyCode::Enter => {
                let q = self.input.text.trim().to_string();
                if !q.is_empty() && self.busy {
                    self.notice = Some("still answering; press Ctrl-C to stop".into());
                } else if !q.is_empty() {
                    self.input.take();
                    return Action::Submit(q);
                }
            }
            KeyCode::Tab if !self.panes.is_empty() => self.focus = (self.focus + 1) % self.panes.len(),
            KeyCode::BackTab if !self.panes.is_empty() => {
                self.focus = (self.focus + self.panes.len() - 1) % self.panes.len();
            }
            KeyCode::Up => self.scroll(-1),
            KeyCode::Down => self.scroll(1),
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
        let [top, input, status] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(3), Constraint::Length(1)]).areas(f.area());
        let cols = Layout::horizontal(vec![Constraint::Fill(1); self.panes.len().max(1)]).split(top);
        for (i, (p, &area)) in self.panes.iter_mut().zip(cols.iter()).enumerate() {
            p.draw(f, area, i == self.focus, self.clock.unwrap_or_else(Instant::now), self.live, self.sources);
        }
        self.draw_input(f, input);
        let status_text = self.notice.as_deref().unwrap_or(HELP);
        f.render_widget(Paragraph::new(status_text).dim(), status);
    }

    fn draw_input(&self, f: &mut Frame, area: Rect) {
        let title = if self.busy { " answering… (Ctrl-C to stop) " } else { " ask " };
        let block = Block::bordered().title(title).border_style(Style::new().fg(Color::Cyan));
        let inner = block.inner(area);
        let (shown, x) = self.input.view(inner.width);
        f.render_widget(Paragraph::new(shown).block(block), area);
        f.set_cursor_position(Position::new(inner.x + x, inner.y));
    }
}

impl Pane {
    fn draw(&mut self, f: &mut Frame, area: Rect, focused: bool, now: Instant, live: bool, sources: bool) {
        let (mark, color) = match self.blocks.last() {
            Some(Entry::Turn(t)) => match t.state {
                TurnState::Answering => ("…", Color::Yellow),
                TurnState::Done { .. } => ("✓", Color::Green),
                TurnState::Failed(_) => ("✗", Color::Red),
                TurnState::Stopped => ("■", Color::DarkGray),
            },
            _ => ("", Color::DarkGray),
        };
        let border = if focused { Style::new().fg(Color::Cyan) } else { Style::new().fg(Color::DarkGray) };
        let mut title = vec![
            Span::raw(" "),
            Span::styled(self.ch.label(), Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(" "),
            Span::styled(mark, Style::new().fg(color)),
            Span::raw(" "),
        ];
        if let Some(Entry::Turn(t)) = self.blocks.last() {
            title.push(Span::styled(t.timing(now), Style::new().fg(Color::DarkGray)));
            title.push(Span::raw(" "));
        }
        let title = Line::from(title);
        let block = Block::bordered().title(title).border_style(border);
        let inner = block.inner(area);
        let width = usize::from(inner.width.max(1));
        let lines: Vec<Line> = self
            .lines(live, sources)
            .into_iter()
            .flat_map(|(text, style)| wrap(&text, width).into_iter().map(move |l| Line::styled(l, style)))
            .collect();
        let total = u16::try_from(lines.len()).unwrap_or(u16::MAX);
        let para = Paragraph::new(lines);
        self.height = inner.height;
        self.area = area;
        self.max_scroll = total.saturating_sub(inner.height);
        let y = self.scroll.map_or(self.max_scroll, |s| s.min(self.max_scroll));
        f.render_widget(para.scroll((y, 0)), inner);
        f.render_widget(block, area);
    }

    /// The pane's text as unwrapped lines with their style.
    fn lines(&self, live: bool, sources: bool) -> Vec<(String, Style)> {
        let dim = Style::new().fg(Color::DarkGray);
        let mut out = vec![];
        for b in &self.blocks {
            let t = match b {
                Entry::Note(n) => {
                    out.push((n.clone(), dim));
                    out.push((String::new(), Style::new()));
                    continue;
                }
                Entry::Turn(t) => t,
            };
            out.push((format!("› {}", t.question), Style::new().fg(Color::Cyan).bold()));
            let done = !matches!(t.state, TurnState::Answering);
            if (live || done) && !t.text.trim().is_empty() {
                out.extend(t.text.trim_start_matches('\n').lines().map(markdown_line));
            } else if !done {
                out.push(("…".into(), dim));
            }
            match &t.state {
                TurnState::Answering => {}
                TurnState::Done { related, sources: src } => {
                    if sources && let Some(s) = src {
                        out.push((String::new(), Style::new()));
                        out.extend(s.lines().map(|l| (l.to_string(), dim)));
                    }
                    if !related.is_empty() {
                        out.push((format!("相关问题: {}", related.join(" · ")), dim));
                    }
                }
                TurnState::Failed(e) => out.push((format!("error: {e}"), Style::new().fg(Color::Red))),
                TurnState::Stopped => out.push(("(stopped)".into(), dim)),
            }
            out.push((String::new(), Style::new()));
        }
        out
    }
}

/// One line of answer markdown: headings in bold, the rest as written.
fn markdown_line(l: &str) -> (String, Style) {
    let l = l.replace('\t', "    ");
    let style = if l.trim_start().starts_with('#') { Style::new().bold() } else { Style::new() };
    (l, style)
}

/// Splits `s` into lines of at most `width` columns. Breaks anywhere in CJK text, and at
/// the last space before an ASCII word that would not fit.
///
/// ratatui's own wrapper can return a line one column too wide when CJK text and spaces
/// mix; the last wide char then covers the column border and diff redraws leave it broken.
fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut out = vec![];
    let mut line = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width && !line.is_empty() {
            let cut = if c.is_whitespace() {
                None
            } else {
                line.rfind(' ').filter(|&i| i > 0 && line[i + 1..].chars().all(|c| c.is_ascii_graphic()))
            };
            match cut {
                Some(i) => {
                    let rest = line[i + 1..].to_string();
                    line.truncate(i);
                    out.push(std::mem::replace(&mut line, rest));
                    used = line.chars().map(|c| c.width().unwrap_or(0)).sum();
                }
                None => {
                    out.push(std::mem::take(&mut line));
                    used = 0;
                }
            }
            if c == ' ' && line.is_empty() {
                continue;
            }
        }
        line.push(c);
        used += w;
    }
    out.push(line);
    out
}

/// A one-line text field with readline (emacs-mode) keys. `cursor` counts chars.
#[derive(Default)]
struct Input {
    text: String,
    cursor: usize,
    /// The last text cut by Ctrl-W/U/K or Alt-D/Backspace, for Ctrl-Y.
    killed: String,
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
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = len,
            KeyCode::Char('b') if ctrl => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Char('f') if ctrl => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Char('w') if ctrl => self.kill(self.word_back(blank_word), self.cursor),
            KeyCode::Char('u') if ctrl => self.kill(0, self.cursor),
            KeyCode::Char('k') if ctrl => self.kill(self.cursor, len),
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
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = len,
            _ => {}
        }
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cut(self.cursor - 1, self.cursor);
        }
    }

    /// The part of the text that fits in `width` columns with the cursor visible,
    /// and the cursor's column within it.
    fn view(&self, width: u16) -> (String, u16) {
        let width = usize::from(width.max(1));
        let w = |c: char| c.width().unwrap_or(0);
        let before: usize = self.text.chars().take(self.cursor).map(w).sum();
        // Keep one column free for the cursor at the end.
        let skip = before.saturating_sub(width - 1);
        let (mut shown, mut skipped, mut used) = (String::new(), 0, 0);
        for c in self.text.chars() {
            if skipped < skip {
                skipped += w(c);
                continue;
            }
            if used + w(c) > width {
                break;
            }
            used += w(c);
            shown.push(c);
        }
        (shown, u16::try_from(before.saturating_sub(skipped)).unwrap_or(0))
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

    fn ctrl(c: char) -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
    }

    #[test]
    fn columns_stream_side_by_side() {
        let mut app = App::new(&[Channel::Qq, Channel::Kagi], true, false);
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
        let mut app = App::new(&[Channel::Qq, Channel::Metaso], true, false);
        app.begin("q");
        let s = screen(&mut app, 80, 8);
        assert!(s.contains("元宝 … ⌛0.") && !s.contains('⚡'), "{s}");
        app.delta(Channel::Qq, "\n");
        assert!(!screen(&mut app, 80, 8).contains('⚡'), "blank text is not the first text");
        app.delta(Channel::Qq, "hi");
        assert!(screen(&mut app, 80, 8).contains("元宝 … ⚡0."));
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
        assert!(s.contains("秘塔 ■ ⌛"), "a stopped channel keeps its time: {s}");
        // Times stop counting once a channel is done.
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(screen(&mut app, 80, 8), s);
    }

    #[test]
    fn text_mode_waits_for_the_answer() {
        let mut app = App::new(&[Channel::Qq], false, false);
        app.begin("q");
        app.delta(Channel::Qq, "partial");
        assert!(!screen(&mut app, 40, 8).contains("partial"));
        app.answer(Channel::Qq, Ok(Answer { text: "whole".into(), ..Default::default() }));
        assert!(screen(&mut app, 40, 8).contains("whole"));
    }

    #[test]
    fn stop_marks_unfinished_channels() {
        let mut app = App::new(&[Channel::Qq, Channel::Kagi], true, false);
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
        let mut app = App::new(&[Channel::Qq], true, false);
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
        let mut app = App::new(&[Channel::Qq], true, false);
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
        let mut app = App::new(&[Channel::Qq, Channel::Metaso], true, false);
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
        let mut app = App::new(&[Channel::Qq], true, false);
        app.input.insert_str("ab");
        app.input.cursor = 0;
        assert_eq!(app.handle(ctrl('d')), Action::None);
        assert_eq!(app.input.text, "b");
        app.handle(ctrl('d'));
        assert_eq!(app.handle(ctrl('d')), Action::Quit);
    }

    #[test]
    fn input_edits_wide_chars() {
        let mut i = Input::default();
        i.insert_str("ab元宝");
        i.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        i.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(i.text, "ab宝");
        assert_eq!(i.view(20), ("ab宝".into(), 2));
        // A narrow field scrolls so the cursor stays visible.
        i.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(i.view(3), ("宝".into(), 2));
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
        let mut app = App::new(&[Channel::Qq, Channel::Kagi], true, false);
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
