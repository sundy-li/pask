//! Answer markdown as styled lines for the TUI: headings, bold, italic, strikethrough,
//! inline code, fenced code blocks, lists, quotes, rules, tables and `[text](url)` links.
//! It works line by line and leaves anything it does not recognise (or an unclosed `**`
//! while the answer is still streaming) as written.

use ratatui::style::{Modifier, Style};

/// The styles markdown is drawn with; the TUI builds them from its theme.
#[derive(Clone, Copy, Debug, Default)]
pub struct Styles {
    /// False keeps the code markers (backticks, fences), which colors would replace.
    pub color: bool,
    pub heading: Style,
    pub bullet: Style,
    /// Code: inline code, and the band of a code block.
    pub code: Style,
    /// The language label on the first row of a code block.
    pub fence: Style,
    pub quote: Style,
    /// Rules and table borders.
    pub rule: Style,
    /// Colors code blocks whose language is known; `None` draws them in `code` only.
    pub code_theme: Option<&'static syntect::highlighting::Theme>,
}

/// One line as drawn: chars, a style for the whole line, styles for char ranges on top
/// of it, and the char ranges that link to a URL.
#[derive(Debug, Default, PartialEq)]
pub struct MdLine {
    pub chars: Vec<char>,
    pub style: Style,
    pub spans: Vec<(usize, usize, Style)>,
    pub links: Vec<(usize, usize, String)>,
}

impl MdLine {
    pub fn plain(text: impl AsRef<str>, style: Style) -> Self {
        Self { chars: text.as_ref().chars().collect(), style, ..Default::default() }
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }
}

/// The lines of `text`. A rule spans `width` columns.
pub fn render(text: &str, st: &Styles, width: usize) -> Vec<MdLine> {
    let mut out = vec![];
    // The open code fence (``` or ~~~, maybe longer) and its language, if inside a code
    // block, and the block's lines so far.
    let mut fence: Option<(String, String)> = None;
    let mut code: Vec<String> = vec![];
    for raw in text.lines() {
        let line = raw.replace('\t', "    ");
        let t = line.trim_start();
        let indent = &line[..line.len() - t.len()];
        if let Some((f, lang)) = &fence {
            if t.starts_with(f.as_str()) && t[f.len()..].trim().is_empty() {
                code_block(lang, std::mem::take(&mut code), st, &mut out);
                fence = None;
                if !st.color {
                    out.push(MdLine::plain(&line, Style::new()));
                }
            } else {
                code.push(line);
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            let mark: String = t.chars().take_while(|&c| c == t.as_bytes()[0] as char).collect();
            let lang = t[mark.len()..].trim();
            out.push(if st.color { MdLine::plain(lang, st.fence) } else { MdLine::plain(&line, Style::new()) });
            fence = Some((mark, lang.to_string()));
            continue;
        }
        let hashes = t.bytes().take_while(|&c| c == b'#').count();
        if (1..=6).contains(&hashes) && (t.len() == hashes || t.as_bytes()[hashes] == b' ') {
            let mut b = Builder::default();
            inline(&chars(t[hashes..].trim()), Style::new(), st, &mut b);
            out.push(b.finish(st.heading));
            continue;
        }
        if is_rule(t) {
            out.push(MdLine::plain("─".repeat(width.max(1)), st.rule));
            continue;
        }
        let mut b = Builder::default();
        b.push(indent, Style::new());
        if t.starts_with('>') {
            let depth = t.chars().take_while(|&c| c == '>' || c == ' ').filter(|&c| c == '>').count();
            let body = t.trim_start_matches(['>', ' ']);
            b.push(&"│ ".repeat(depth), st.quote);
            inline(&chars(body), Style::new(), st, &mut b);
            out.push(b.finish(st.quote));
            continue;
        }
        if t.starts_with('|') {
            table_row(t, st, &mut b);
            out.push(b.finish(Style::new()));
            continue;
        }
        let body = if let Some(r) = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
            b.push("• ", st.bullet);
            r
        } else if let Some(n) = ordered_marker(t) {
            b.push(&t[..n], st.bullet);
            &t[n..]
        } else {
            t
        };
        inline(&chars(body), Style::new(), st, &mut b);
        out.push(b.finish(Style::new()));
    }
    // A block still streaming in, or never closed.
    if let Some((_, lang)) = &fence {
        code_block(lang, code, st, &mut out);
    }
    out
}

/// A code block's lines on the code band, colored by its language when that is known.
fn code_block(lang: &str, lines: Vec<String>, st: &Styles, out: &mut Vec<MdLine>) {
    let spans = st.code_theme.and_then(|t| crate::syntax::highlight(lang, &lines, t));
    for (i, l) in lines.into_iter().enumerate() {
        let mut line = MdLine::plain(&l, st.code);
        if let Some(s) = &spans {
            line.spans = s[i].clone();
        }
        out.push(line);
    }
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `---`, `***`, `___`, maybe with spaces between.
fn is_rule(t: &str) -> bool {
    let t: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && ["-", "*", "_"].iter().any(|c| t.chars().all(|x| x.to_string() == *c))
}

/// The length of a `1. ` or `1) ` marker at the start of `t`.
fn ordered_marker(t: &str) -> Option<usize> {
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &t.as_bytes()[digits..];
    ((1..=9).contains(&digits) && rest.len() >= 2 && matches!(rest[0], b'.' | b')') && rest[1] == b' ')
        .then_some(digits + 2)
}

/// A table row: cells with inline markdown between dim `|`s; the `|---|` row all dim.
fn table_row(t: &str, st: &Styles, b: &mut Builder) {
    if t.chars().all(|c| "|-: ".contains(c)) {
        b.push(t, st.rule);
        return;
    }
    for (i, cell) in t.split('|').enumerate() {
        if i > 0 {
            b.push("|", st.rule);
        }
        inline(&chars(cell), Style::new(), st, b);
    }
}

#[derive(Default)]
struct Builder {
    chars: Vec<char>,
    spans: Vec<(usize, usize, Style)>,
    links: Vec<(usize, usize, String)>,
}

impl Builder {
    fn push(&mut self, s: &str, style: Style) {
        s.chars().for_each(|c| self.push_char(c, style));
    }

    fn push_char(&mut self, c: char, style: Style) {
        let i = self.chars.len();
        self.chars.push(c);
        if style == Style::new() {
            return;
        }
        match self.spans.last_mut() {
            Some((_, e, s)) if *e == i && *s == style => *e += 1,
            _ => self.spans.push((i, i + 1, style)),
        }
    }

    fn finish(self, style: Style) -> MdLine {
        MdLine { chars: self.chars, style, spans: self.spans, links: self.links }
    }
}

/// Inline markdown in `s`, drawn in `style` plus what the markers add.
fn inline(s: &[char], style: Style, st: &Styles, b: &mut Builder) {
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c == '\\' && s.get(i + 1).is_some_and(char::is_ascii_punctuation) {
            b.push_char(s[i + 1], style);
            i += 2;
            continue;
        }
        if c == '`' {
            let n = s[i..].iter().take_while(|&&x| x == '`').count();
            if let Some(j) = close_code(s, i + n, n) {
                if st.color {
                    let code: String = s[i + n..j].iter().collect();
                    b.push(code.trim(), style.patch(st.code));
                } else {
                    s[i..j + n].iter().for_each(|&c| b.push_char(c, style));
                }
                i = j + n;
            } else {
                s[i..i + n].iter().for_each(|&c| b.push_char(c, style));
                i += n;
            }
            continue;
        }
        let pair = s.get(i + 1) == Some(&c);
        if pair && matches!(c, '*' | '_' | '~')
            && let Some(j) = close(s, i + 2, &[c, c])
        {
            let m = if c == '~' { Modifier::CROSSED_OUT } else { Modifier::BOLD };
            inline(&s[i + 2..j], style.add_modifier(m), st, b);
            i = j + 2;
            continue;
        }
        if !pair && matches!(c, '*' | '_')
            && let Some(j) = close(s, i + 1, &[c])
        {
            inline(&s[i + 1..j], style.add_modifier(Modifier::ITALIC), st, b);
            i = j + 1;
            continue;
        }
        if c == '['
            && let Some((text_end, url, end)) = md_link(s, i)
        {
            // The TUI draws links; a link that is not to the web is just its text.
            let web = url.starts_with("https://") || url.starts_with("http://");
            let start = b.chars.len();
            inline(&s[i + 1..text_end], style, st, b);
            if web {
                b.links.push((start, b.chars.len(), url));
            }
            i = end + 1;
            continue;
        }
        b.push_char(c, style);
        i += 1;
    }
}

/// Where a run of exactly `n` backticks closes a code span opened before `from`.
fn close_code(s: &[char], from: usize, n: usize) -> Option<usize> {
    let mut j = from;
    while j < s.len() {
        let run = s[j..].iter().take_while(|&&x| x == '`').count();
        if run == n && j > from {
            return Some(j);
        }
        j += run.max(1);
    }
    None
}

/// Where delimiter `d` closes an emphasis opened before `from`: the text inside must not
/// start or end with a space, `_` must not sit inside a word (snake_case), and a single
/// `*` or `_` is not half of a double one.
fn close(s: &[char], from: usize, d: &[char]) -> Option<usize> {
    let c = d[0];
    let word = |i: Option<&char>| i.is_some_and(|c| c.is_alphanumeric());
    if from >= s.len() || s[from].is_whitespace() || (c == '_' && word((from - d.len()).checked_sub(1).and_then(|i| s.get(i)))) {
        return None;
    }
    let mut j = from + 1;
    while j + d.len() <= s.len() {
        let here = &s[j..j + d.len()] == d;
        let single_ok = d.len() > 1 || (s.get(j + 1) != Some(&c) && s[j - 1] != c);
        if here && single_ok && !s[j - 1].is_whitespace() && !(c == '_' && word(s.get(j + d.len()))) {
            return Some(j);
        }
        j += 1;
    }
    None
}

/// A `[text](url)` link at `i`: where the text ends, the URL, and the closing `)`.
fn md_link(s: &[char], i: usize) -> Option<(usize, String, usize)> {
    let k = i + 1 + s[i + 1..].iter().position(|&c| c == ']')?;
    if s.get(k + 1) != Some(&'(') || s[i + 1..k].contains(&'[') || k == i + 1 {
        return None;
    }
    let mut depth = 0;
    for (m, &c) in s.iter().enumerate().skip(k + 2) {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => {
                let target: String = s[k + 2..m].iter().collect();
                // A title after the URL ([a](url "title")) is dropped.
                let url = target.split_whitespace().next().unwrap_or("").to_string();
                return Some((k, url, m));
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::*;

    fn styles(color: bool) -> Styles {
        Styles {
            color,
            heading: Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD),
            bullet: Style::new().fg(Color::Blue),
            code: Style::new().fg(Color::Indexed(252)).bg(Color::Indexed(235)),
            fence: Style::new().fg(Color::Indexed(245)).bg(Color::Indexed(235)),
            quote: Style::new().add_modifier(Modifier::ITALIC),
            rule: Style::new().fg(Color::DarkGray),
            code_theme: None,
        }
    }

    /// The line's text, with the styled ranges marked as `[text|style]`.
    fn show(l: &MdLine) -> String {
        let mut out = String::new();
        let mut i = 0;
        for &(s, e, st) in &l.spans {
            out.extend(&l.chars[i..s]);
            let m = st.add_modifier;
            let tag = match st.fg {
                Some(Color::Indexed(252)) => "code",
                Some(Color::Blue) => "blue",
                Some(Color::DarkGray) => "dim",
                _ if m.contains(Modifier::BOLD) => "bold",
                _ if m.contains(Modifier::ITALIC) => "italic",
                _ if m.contains(Modifier::CROSSED_OUT) => "crossed_out",
                _ => "?",
            };
            out.push_str(&format!("[{}|{tag}]", l.chars[s..e].iter().collect::<String>()));
            i = e;
        }
        out.extend(&l.chars[i..]);
        out
    }

    fn one(s: &str) -> String {
        show(&render(s, &styles(true), 10)[0])
    }

    #[test]
    fn inline_markers_become_styles() {
        assert_eq!(one("This uses **iterative partitioning** here"), "This uses [iterative partitioning|bold] here");
        assert_eq!(one("an *aside* and _this_ and ~~old~~"), "an [aside|italic] and [this|italic] and [old|crossed_out]");
        assert_eq!(one("call `quick_sort(&mut v)` now"), "call [quick_sort(&mut v)|code] now");
        assert_eq!(one("``a ` b`` x"), "[a ` b|code] x");
        assert_eq!(one("**bold `code` in it**"), "[bold |bold][code|code][ in it|bold]");
        // Left alone: snake_case, a lone `*`, math, an escaped marker, and a `**` still
        // waiting for its other half mid-stream.
        assert_eq!(one("my_var_name and 2 * 3 * 4"), "my_var_name and 2 * 3 * 4");
        assert_eq!(one(r"a \*not\* b"), "a *not* b");
        assert_eq!(one("so far **unclosed"), "so far **unclosed");
        assert_eq!(one("`unclosed"), "`unclosed");
    }

    #[test]
    fn links_show_their_text_and_open_their_url() {
        let l = &render("see [Rust 官网](https://www.rust-lang.org/zh-CN/) and [x](#a)", &styles(true), 10)[0];
        assert_eq!(l.text(), "see Rust 官网 and x");
        assert_eq!(l.links, [(4, 11, "https://www.rust-lang.org/zh-CN/".to_string())]);
        assert_eq!(render("[a](https://a.cn/x_(1) \"t\")", &styles(true), 10)[0].links[0].2, "https://a.cn/x_(1)");
        assert_eq!(one("[citation:3] and [](x)"), "[citation:3] and [](x)");
    }

    #[test]
    fn block_elements() {
        let md = "# Quick *Sort*\n\n- one **1**\n  * two\n3. three\n> quoted `x`\n---\n| a | **b** |\n|---|:-:|";
        let got: Vec<String> = render(md, &styles(true), 5).iter().map(show).collect();
        assert_eq!(
            got,
            [
                "Quick [Sort|italic]",
                "",
                "[• |blue]one [1|bold]",
                "  [• |blue]two",
                "[3. |blue]three",
                "[│ |italic]quoted [x|code]",
                "─────",
                "[||dim] a [||dim] [b|bold] [||dim]",
                "[|---|:-:||dim]",
            ],
            "{got:#?}"
        );
        let l = render("## 标题", &styles(true), 5);
        assert_eq!((l[0].text(), l[0].style.fg), ("标题".to_string(), Some(Color::Blue)));
        // Not headings or lists.
        assert_eq!(one("#hashtag"), "#hashtag");
        assert_eq!(one("1.5 times"), "1.5 times");
    }

    #[test]
    fn code_blocks_sit_on_a_band_without_their_fences() {
        let md = "Here:\n```rust\nfn main() {\n\tlet x = **y**;\n}\n```\nafter `x`";
        let l = render(md, &styles(true), 10);
        let text: Vec<String> = l.iter().map(MdLine::text).collect();
        assert_eq!(text, ["Here:", "rust", "fn main() {", "    let x = **y**;", "}", "after x"]);
        assert_eq!(l[1].style.fg, Some(Color::Indexed(245)), "the language label");
        assert!(l[2..5].iter().all(|l| l.style.bg == Some(Color::Indexed(235)) && l.spans.is_empty()));
        assert_eq!(l[5].style, Style::new());
        // A longer fence holds a shorter one; an unclosed block runs to the end.
        let l = render("````md\n```\nx\n````\nok", &styles(true), 10);
        assert_eq!(l.iter().map(MdLine::text).collect::<Vec<_>>(), ["md", "```", "x", "ok"]);
        assert!(render("```\nstreaming", &styles(true), 10)[1].style.bg.is_some());
    }

    #[test]
    fn code_blocks_are_highlighted_by_language() {
        let st = Styles { code_theme: crate::syntax::theme(crate::syntax::DEFAULT_THEME).map(|t| t.1), ..styles(true) };
        let l = render("```rust\nfn main() {}\n```\n```\nplain\n```\n```py\nx = 1", &st, 10);
        assert_eq!(l.iter().map(MdLine::text).collect::<Vec<_>>(), ["rust", "fn main() {}", "", "plain", "py", "x = 1"]);
        assert!(!l[1].spans.is_empty() && l[1].style.bg == Some(Color::Indexed(235)), "colored, on the band");
        assert!(l[3].spans.is_empty(), "no language, no colors");
        assert!(!l[5].spans.is_empty(), "a block still streaming is colored too");
    }

    #[test]
    fn without_colors_code_keeps_its_markers() {
        let md = "use `x`\n```rust\nlet a;\n```";
        let text: Vec<String> = render(md, &styles(false), 10).iter().map(MdLine::text).collect();
        assert_eq!(text, ["use `x`", "```rust", "let a;", "```"]);
    }
}
