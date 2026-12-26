//! Renders answers in the format picked with `--output`.
//!
//! Channels report text as it arrives (`delta`) and the whole answer when they finish
//! (`answer`). Each format decides what to print from those two calls; see
//! `docs/cli-reference.md` section "Output formats" for the JSON event protocol.

use std::io::Write;

use anyhow::Result;
use clap::ValueEnum;
use serde_json::{Value, json};

use crate::{Answer, Channel};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// Each whole answer, printed when it is complete
    Text,
    /// Answer text printed as it arrives, one channel at a time
    Stream,
    /// One JSON event per line: question, answer/error, done
    Json,
    /// Like json, plus a delta event for every piece of text as it arrives
    StreamJson,
}

pub struct Output {
    w: Box<dyn Write>,
    format: Format,
    sources: bool,
    turn: u64,
    /// Channels that have not finished the current question.
    waiting: Vec<Channel>,
    /// `stream` only: the channel whose text is printing right now.
    live: Option<Live>,
    /// `stream` only: channels held back while another one prints, in arrival order.
    queue: Vec<Slot>,
    /// Set when Ctrl-C ended the current question; the waiting channels are dropped.
    pub interrupted: bool,
}

struct Live {
    ch: Channel,
    /// Text printed so far, to tell whether the final answer still needs printing.
    shown: String,
}

struct Slot {
    ch: Channel,
    buf: String,
    result: Option<Result<Answer>>,
}

impl Output {
    pub fn new(w: Box<dyn Write>, format: Format, sources: bool) -> Self {
        Self { w, format, sources, turn: 0, waiting: vec![], live: None, queue: vec![], interrupted: false }
    }

    /// Starts a new question sent to `channels`.
    pub fn begin(&mut self, question: &str, channels: &[Channel]) {
        self.turn += 1;
        self.waiting = channels.to_vec();
        match self.format {
            Format::Text | Format::Stream => eprintln!("\x1b[2m…\x1b[0m"),
            Format::Json | Format::StreamJson => self.event(json!({
                "type": "question",
                "turn": self.turn,
                "text": question,
                "channels": channels.iter().map(|c| c.id()).collect::<Vec<_>>(),
            })),
        }
    }

    /// A piece of `ch`'s answer text, in the order it arrived.
    pub fn delta(&mut self, ch: Channel, text: &str) {
        match self.format {
            Format::Text | Format::Json => {}
            Format::StreamJson => {
                self.event(json!({"type": "delta", "turn": self.turn, "channel": ch.id(), "text": text}));
            }
            Format::Stream => match &mut self.live {
                Some(live) if live.ch == ch => write_live(&mut self.w, live, text),
                Some(_) => self.slot(ch).buf.push_str(text),
                None => {
                    let mut live = Live { ch, shown: String::new() };
                    print_header(&mut self.w, ch);
                    write_live(&mut self.w, &mut live, text);
                    self.live = Some(live);
                }
            },
        }
    }

    /// `ch` finished the current question.
    pub fn answer(&mut self, ch: Channel, r: Result<Answer>) {
        self.waiting.retain(|c| *c != ch);
        match self.format {
            Format::Text => print_whole(&mut self.w, ch, &r, self.sources),
            Format::Json | Format::StreamJson => self.event(answer_event(self.turn, ch, &r)),
            Format::Stream => {
                if self.live.as_ref().is_some_and(|l| l.ch == ch) {
                    let live = self.live.take().expect("checked above");
                    finish_live(&mut self.w, &live, &r, self.sources);
                } else {
                    self.slot(ch).result = Some(r);
                }
                if self.live.is_none() {
                    self.promote();
                }
            }
        }
    }

    /// Ends the current question. `session` is what `--resume` needs to continue
    /// every channel's conversation (JSON formats only).
    pub fn end(&mut self, session: Value) {
        let interrupted = std::mem::take(&mut self.interrupted);
        if self.format == Format::Stream && interrupted {
            if self.live.take().is_some() {
                let _ = writeln!(self.w);
            }
            // Answers that finished while another channel was printing are complete; show them.
            for slot in std::mem::take(&mut self.queue) {
                if let Some(r) = slot.result {
                    print_whole(&mut self.w, slot.ch, &r, self.sources);
                }
            }
        }
        let dropped: Vec<&str> = self.waiting.iter().map(|c| c.id()).collect();
        if interrupted {
            eprintln!("\x1b[31m(interrupted, {} answer(s) dropped)\x1b[0m", dropped.len());
        }
        if matches!(self.format, Format::Json | Format::StreamJson) {
            self.event(json!({"type": "done", "turn": self.turn, "dropped": dropped, "session": session}));
        }
        self.waiting.clear();
    }

    fn slot(&mut self, ch: Channel) -> &mut Slot {
        let i = match self.queue.iter().position(|s| s.ch == ch) {
            Some(i) => i,
            None => {
                self.queue.push(Slot { ch, buf: String::new(), result: None });
                self.queue.len() - 1
            }
        };
        &mut self.queue[i]
    }

    /// Prints held-back channels in arrival order until one of them is still answering.
    fn promote(&mut self) {
        while !self.queue.is_empty() {
            let slot = self.queue.remove(0);
            let mut live = Live { ch: slot.ch, shown: String::new() };
            if slot.buf.is_empty()
                && let Some(r) = &slot.result
            {
                print_whole(&mut self.w, slot.ch, r, self.sources);
                continue;
            }
            print_header(&mut self.w, slot.ch);
            write_live(&mut self.w, &mut live, &slot.buf);
            match &slot.result {
                Some(r) => finish_live(&mut self.w, &live, r, self.sources),
                None => {
                    self.live = Some(live);
                    return;
                }
            }
        }
    }

    fn event(&mut self, v: Value) {
        let _ = writeln!(self.w, "{v}");
        let _ = self.w.flush();
    }
}

fn answer_event(turn: u64, ch: Channel, r: &Result<Answer>) -> Value {
    match r {
        Ok(a) => json!({
            "type": "answer",
            "turn": turn,
            "channel": ch.id(),
            "text": a.text,
            "related": a.related,
            "sources": a.sources,
        }),
        Err(e) => json!({"type": "error", "turn": turn, "channel": ch.id(), "message": format!("{e:#}")}),
    }
}

type W<'a> = &'a mut dyn Write;

fn print_header(w: W, ch: Channel) {
    let _ = writeln!(w, "\n\x1b[1;36m[{}]\x1b[0m", ch.label());
}

fn write_live(w: W, live: &mut Live, text: &str) {
    // Answers often open with blank lines; drop them so the text starts under the header.
    let text = if live.shown.is_empty() { text.trim_start() } else { text };
    if text.is_empty() {
        return;
    }
    live.shown.push_str(text);
    let _ = w.write_all(text.as_bytes());
    let _ = w.flush();
}

/// Ends a streamed answer: the text is already on screen, so only the extras follow.
fn finish_live(w: W, live: &Live, r: &Result<Answer>, sources: bool) {
    match r {
        Ok(a) => {
            if live.shown.trim().is_empty() {
                let _ = writeln!(w, "{}", a.text);
            } else {
                let _ = writeln!(w);
            }
            print_extras(w, a, sources);
        }
        Err(e) => {
            let _ = writeln!(w);
            eprintln!("\x1b[31m[{}] error: {e:#}\x1b[0m", live.ch.label());
        }
    }
    let _ = writeln!(w);
    let _ = w.flush();
}

fn print_whole(w: W, ch: Channel, r: &Result<Answer>, sources: bool) {
    match r {
        Ok(a) => {
            print_header(w, ch);
            let _ = writeln!(w, "{}", a.text);
            print_extras(w, a, sources);
        }
        Err(e) => eprintln!("\n\x1b[31m[{}] error: {e:#}\x1b[0m", ch.label()),
    }
    let _ = writeln!(w);
    let _ = w.flush();
}

fn print_extras(w: W, a: &Answer, sources: bool) {
    if sources && let Some(s) = &a.sources {
        let _ = writeln!(w, "\n\x1b[2m{s}\x1b[0m");
    }
    if !a.related.is_empty() {
        let _ = writeln!(w, "\x1b[2m相关问题: {}\x1b[0m", a.related.join(" · "));
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use anyhow::anyhow;

    use super::*;

    #[derive(Clone, Default)]
    struct Buf(Rc<RefCell<Vec<u8>>>);

    impl Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Buf {
        /// The output so far, without ANSI colors.
        fn text(&self) -> String {
            let s = String::from_utf8(self.0.borrow().clone()).unwrap();
            let mut out = String::new();
            let mut chars = s.chars();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    chars.by_ref().find(|&c| c == 'm');
                } else {
                    out.push(c);
                }
            }
            out
        }
    }

    fn answer(text: &str) -> Result<Answer> {
        Ok(Answer { text: text.into(), related: vec!["r".into()], sources: None })
    }

    #[test]
    fn stream_prints_one_channel_at_a_time() {
        let buf = Buf::default();
        let mut o = Output::new(Box::new(buf.clone()), Format::Stream, false);
        o.begin("q", &[Channel::Qq, Channel::Kagi]);
        o.delta(Channel::Kagi, "\nK1");
        o.delta(Channel::Qq, "Q1");
        o.delta(Channel::Kagi, "K2");
        assert_eq!(buf.text(), "\n[Kagi]\nK1K2");
        o.delta(Channel::Qq, "Q2");
        o.answer(Channel::Kagi, answer("K1K2"));
        // Kagi is done, so 元宝's held-back text follows and it goes live.
        assert_eq!(buf.text(), "\n[Kagi]\nK1K2\n相关问题: r\n\n\n[元宝]\nQ1Q2");
        o.delta(Channel::Qq, "Q3");
        o.answer(Channel::Qq, answer("Q1Q2Q3"));
        o.end(Value::Null);
        assert_eq!(buf.text(), "\n[Kagi]\nK1K2\n相关问题: r\n\n\n[元宝]\nQ1Q2Q3\n相关问题: r\n\n");
    }

    #[test]
    fn stream_prints_answers_without_deltas_whole() {
        let buf = Buf::default();
        let mut o = Output::new(Box::new(buf.clone()), Format::Stream, false);
        o.begin("q", &[Channel::Qq, Channel::Kagi]);
        o.delta(Channel::Qq, "Q1");
        o.answer(Channel::Kagi, answer("K"));
        assert_eq!(buf.text(), "\n[元宝]\nQ1");
        o.answer(Channel::Qq, answer("Q1"));
        assert_eq!(buf.text(), "\n[元宝]\nQ1\n相关问题: r\n\n\n[Kagi]\nK\n相关问题: r\n\n");
    }

    fn events(buf: &Buf) -> Vec<Value> {
        buf.text().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn stream_json_events() {
        let buf = Buf::default();
        let mut o = Output::new(Box::new(buf.clone()), Format::StreamJson, false);
        o.begin("q1", &[Channel::Qq, Channel::Kagi]);
        o.delta(Channel::Qq, "a");
        o.answer(Channel::Qq, answer("a"));
        o.answer(Channel::Kagi, Err(anyhow!("boom")));
        o.end(json!({"qq": {"uid": "u", "session_id": "s"}, "kagi": null}));
        o.begin("q2", &[Channel::Qq, Channel::Kagi]);
        o.delta(Channel::Kagi, "b");
        o.interrupted = true;
        o.end(Value::Null);
        assert_eq!(
            events(&buf),
            [
                json!({"type": "question", "turn": 1, "text": "q1", "channels": ["qq", "kagi"]}),
                json!({"type": "delta", "turn": 1, "channel": "qq", "text": "a"}),
                json!({"type": "answer", "turn": 1, "channel": "qq", "text": "a", "related": ["r"], "sources": null}),
                json!({"type": "error", "turn": 1, "channel": "kagi", "message": "boom"}),
                json!({"type": "done", "turn": 1, "dropped": [], "session": {"qq": {"uid": "u", "session_id": "s"}, "kagi": null}}),
                json!({"type": "question", "turn": 2, "text": "q2", "channels": ["qq", "kagi"]}),
                json!({"type": "delta", "turn": 2, "channel": "kagi", "text": "b"}),
                json!({"type": "done", "turn": 2, "dropped": ["qq", "kagi"], "session": null}),
            ]
        );
    }

    #[test]
    fn json_has_no_deltas() {
        let buf = Buf::default();
        let mut o = Output::new(Box::new(buf.clone()), Format::Json, false);
        o.begin("q", &[Channel::Qq]);
        o.delta(Channel::Qq, "a");
        o.answer(Channel::Qq, answer("a"));
        o.end(Value::Null);
        let types: Vec<Value> = events(&buf).into_iter().map(|e| e["type"].clone()).collect();
        assert_eq!(types, ["question", "answer", "done"]);
    }
}
