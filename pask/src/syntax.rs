//! Syntax highlighting for the code blocks in answers, with syntect's bundled syntaxes
//! and color themes. Only the text color (and bold/italic) comes from the theme; the
//! block keeps the TUI's code band behind it.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::OnceLock};

use ratatui::style::{Color, Modifier, Style};
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, Theme, ThemeSet},
    parsing::SyntaxSet,
};

/// The color theme used unless `[theme] code_theme` names another.
pub const DEFAULT_THEME: &str = "base16-ocean.dark";

/// Styles for char ranges, one list per line.
pub type LineSpans = Vec<Vec<(usize, usize, Style)>>;

fn syntaxes() -> &'static SyntaxSet {
    static S: OnceLock<SyntaxSet> = OnceLock::new();
    S.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn themes() -> &'static ThemeSet {
    static T: OnceLock<ThemeSet> = OnceLock::new();
    T.get_or_init(ThemeSet::load_defaults)
}

/// The bundled theme called `name`, and its name as a `'static` str.
pub fn theme(name: &str) -> Option<(&'static str, &'static Theme)> {
    themes().themes.get_key_value(name).map(|(k, v)| (k.as_str(), v))
}

pub fn theme_names() -> Vec<&'static str> {
    themes().themes.keys().map(String::as_str).collect()
}

/// Whether the terminal takes 24-bit colors (`COLORTERM=truecolor`); others get the
/// nearest of the 256 colors.
fn truecolor() -> bool {
    static T: OnceLock<bool> = OnceLock::new();
    *T.get_or_init(|| std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit"))
}

/// Highlights the lines of a code block whose fence said `lang` (`rust`, `py`,
/// `rust,ignore`, ...). `None` when no bundled syntax matches.
///
/// Answers are drawn again on every frame while they stream, so results are cached;
/// only the block still growing is highlighted again.
pub fn highlight(lang: &str, lines: &[String], theme: &'static Theme) -> Option<Rc<LineSpans>> {
    let token = lang.split(|c: char| c.is_whitespace() || c == ',' || c == '{').next().filter(|t| !t.is_empty())?;
    let ss = syntaxes();
    let token = token.to_lowercase();
    let syntax = ss.find_syntax_by_token(alias(&token)).or_else(|| ss.find_syntax_by_token(&token))?;
    thread_local! {
        static CACHE: RefCell<HashMap<(String, usize, String), Rc<LineSpans>>> = RefCell::new(HashMap::new());
    }
    let key = (syntax.name.clone(), std::ptr::from_ref(theme) as usize, lines.join("\n"));
    if let Some(hit) = CACHE.with_borrow(|c| c.get(&key).cloned()) {
        return Some(hit);
    }
    let mut h = HighlightLines::new(syntax, theme);
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        let line = format!("{l}\n");
        let mut spans = vec![];
        let mut at = 0;
        for (st, piece) in h.highlight_line(&line, ss).ok()? {
            let n = piece.trim_end_matches('\n').chars().count();
            if n > 0 {
                spans.push((at, at + n, style(st, truecolor())));
            }
            at += n;
        }
        out.push(spans);
    }
    let out = Rc::new(out);
    CACHE.with_borrow_mut(|c| {
        if c.len() >= 64 {
            c.clear();
        }
        c.insert(key, out.clone());
    });
    Some(out)
}

/// Fence names the bundled syntaxes do not know, mapped to one that fits.
fn alias(token: &str) -> &str {
    match token {
        "ts" | "typescript" | "tsx" | "jsx" | "javascript" => "js",
        "shell" | "console" | "zsh" | "bash" => "sh",
        "golang" => "go",
        "py3" | "python3" => "py",
        "c++" => "cpp",
        "objc" | "objective-c" => "m",
        t => t,
    }
}

fn style(st: syntect::highlighting::Style, truecolor: bool) -> Style {
    let c = st.foreground;
    let fg = if truecolor { Color::Rgb(c.r, c.g, c.b) } else { Color::Indexed(xterm_256(c.r, c.g, c.b)) };
    let mut s = Style::new().fg(fg);
    for (f, m) in [(FontStyle::BOLD, Modifier::BOLD), (FontStyle::ITALIC, Modifier::ITALIC), (FontStyle::UNDERLINE, Modifier::UNDERLINED)] {
        if st.font_style.contains(f) {
            s = s.add_modifier(m);
        }
    }
    s
}

/// The nearest xterm 256-color index: the 6x6x6 cube or the gray ramp.
fn xterm_256(r: u8, g: u8, b: u8) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let level = |v: u8| LEVELS.iter().enumerate().min_by_key(|&(_, &l)| l.abs_diff(v)).map_or(0, |(i, _)| i as u8);
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube = (LEVELS[ri as usize], LEVELS[gi as usize], LEVELS[bi as usize]);
    let avg = ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as u8;
    let gi_ramp = (avg.saturating_sub(3) / 10).min(23);
    let gray = 8 + 10 * gi_ramp;
    let dist = |(x, y, z): (u8, u8, u8)| {
        [(x, r), (y, g), (z, b)].iter().map(|&(p, q)| u32::from(p.abs_diff(q)).pow(2)).sum::<u32>()
    };
    if dist((gray, gray, gray)) < dist(cube) { 232 + gi_ramp } else { 16 + 36 * ri + 6 * gi + bi }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    /// The style of the first span covering char `at` of line `line`.
    fn at(spans: &LineSpans, line: usize, at: usize) -> Style {
        spans[line].iter().find(|&&(s, e, _)| s <= at && at < e).unwrap().2
    }

    #[test]
    fn highlights_known_languages() {
        let (_, theme) = theme(DEFAULT_THEME).unwrap();
        let code = lines("fn main() {\n    let s = \"hi\"; // note\n}");
        let spans = highlight("rust", &code, theme).unwrap();
        assert_eq!(spans.len(), 3);
        let (kw, string, comment) = (at(&spans, 0, 0), at(&spans, 1, 13), at(&spans, 1, 20));
        assert!(kw.fg.is_some() && kw.fg != string.fg && string.fg != comment.fg, "{kw:?} {string:?} {comment:?}");
        // Spans cover the line's chars and nothing past them.
        assert_eq!(spans[1].last().unwrap().1, code[1].chars().count());
        // Fence names with extras or aliases.
        for lang in ["rs", "Rust", "rust,ignore", "python", "py", "ts", "bash", "shell", "go", "sql", "json", "c++"] {
            assert!(highlight(lang, &code, theme).is_some(), "{lang}");
        }
        assert!(highlight("", &code, theme).is_none());
        assert!(highlight("no-such-lang", &code, theme).is_none());
    }

    #[test]
    fn same_block_comes_from_the_cache() {
        let (_, theme) = theme(DEFAULT_THEME).unwrap();
        let code = lines("let x = 1;");
        assert!(Rc::ptr_eq(&highlight("rust", &code, theme).unwrap(), &highlight("rust", &code, theme).unwrap()));
    }

    #[test]
    fn maps_to_the_nearest_256_color() {
        assert_eq!(xterm_256(0, 0, 0), 16);
        assert_eq!(xterm_256(255, 255, 255), 231);
        assert_eq!(xterm_256(255, 0, 0), 196);
        assert_eq!(xterm_256(0x80, 0x80, 0x80), 244);
        assert_eq!(xterm_256(0xb4, 0x8e, 0xad), 139);
        assert!(theme_names().contains(&"InspiredGitHub"));
    }
}
