//! The TOML config file, and the secrets read from it or the environment.
//!
//! The file is the first of: `--config <path>`, `$PASK_CONFIG`, and
//! `$XDG_CONFIG_HOME/pask/config.toml` (`~/.config/pask/config.toml`). Only the default
//! path may be missing. See `docs/cli-reference.md` section "Config file" for the keys.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::Channel;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Channels asked when `-c` is not given.
    pub channels: Vec<Channel>,
    pub kagi: KagiConfig,
    pub metaso: MetasoConfig,
    pub gpt: GptConfig,
    pub gemini: GeminiConfig,
    pub browser: BrowserConfig,
    pub theme: ThemeConfig,
}

/// TUI colors. A color is a name (`yellow`, `light-blue`, `dark-gray`, ...), a 256-color
/// index (`"236"`) or `"#rrggbb"`.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeConfig {
    pub color: ColorMode,
    /// Your question's text. Default: navy.
    pub question: Option<String>,
    /// The band behind your question. Default: pale blue.
    pub question_bg: Option<String>,
    /// The focused column's border and tab, the input box, headings and list bullets.
    /// Default: blue.
    pub accent: Option<String>,
    /// Code text, inline and in code blocks. Default: slate.
    pub code: Option<String>,
    /// The band behind code. Default: light gray.
    pub code_bg: Option<String>,
    /// Syntax colors for code blocks: one of syntect's bundled themes, or "none".
    /// Default: InspiredGitHub.
    pub code_theme: Option<String>,
}

/// Whether the TUI uses colors.
#[derive(Default, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ColorMode {
    /// Colors unless `NO_COLOR` is set (https://no-color.org).
    #[default]
    Auto,
    /// Colors even with `NO_COLOR` set.
    Always,
    /// No colors; highlights use reverse video.
    Never,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BrowserConfig {
    /// Chrome, Edge or Chromium executable for `pask login`. Default: the first one found.
    pub path: Option<PathBuf>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MetasoConfig {
    /// Cookie header for metaso.cn, e.g. a logged-in browser's. Optional: without it pask
    /// uses its own visitor id (`tid`).
    pub cookie: Option<String>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GptConfig {
    /// Ask in temporary chats, which stay out of the ChatGPT history and memory. Default: true.
    pub temporary: bool,
}

impl Default for GptConfig {
    fn default() -> Self {
        Self { temporary: true }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeminiConfig {
    /// Ask in temporary chats, which stay out of the Gemini history. Default: true.
    pub temporary: bool,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self { temporary: true }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KagiConfig {
    /// Value of the `kagi_session` cookie.
    pub session: Option<String>,
}

static DATA_DIR_OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Sets a process-wide config/session directory override (used on Android where
/// `HOME` and `XDG_CONFIG_HOME` are typically unset).
pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR_OVERRIDE.set(dir);
}

/// The config directory: explicit override / `$PASK_DATA_DIR`, else
/// `$XDG_CONFIG_HOME/pask`, else `~/.config/pask`, falling back to
/// `<temp_dir>/pask` when `HOME` is unset (e.g. mobile sandboxes).
pub fn dir() -> PathBuf {
    if let Some(dir) = DATA_DIR_OVERRIDE.get() {
        return dir.clone();
    }
    if let Some(dir) = std::env::var_os("PASK_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("pask");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".config").join("pask");
    }
    // wasm32-unknown-unknown has no filesystem: `temp_dir` panics there.
    #[cfg(target_arch = "wasm32")]
    {
        PathBuf::from("/pask")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::temp_dir().join("pask")
    }
}

/// Loads the config file. `flag` is the `--config` value. Returns the path that was read.
pub fn load(flag: Option<&Path>) -> Result<(Config, Option<PathBuf>)> {
    let explicit = flag.map(Path::to_path_buf).or_else(|| std::env::var_os("PASK_CONFIG").map(PathBuf::from));
    let path = explicit.clone().unwrap_or_else(|| dir().join("config.toml"));
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && explicit.is_none() => {
            return Ok((Config::default(), None));
        }
        Err(e) => return Err(e).with_context(|| format!("read config {}", path.display())),
    };
    let config: Config = toml::from_str(&text).with_context(|| format!("parse config {}", path.display()))?;
    if config.kagi.session.is_some() || config.metaso.cookie.is_some() {
        warn_if_shared(&path);
    }
    Ok((config, Some(path)))
}

/// Secrets belong in a file only its owner can read.
fn warn_if_shared(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(path)
            && m.permissions().mode() & 0o077 != 0
        {
            eprintln!("pask: {} holds a session cookie but others can read it; run chmod 600 on it", path.display());
        }
    }
}

/// The Kagi `kagi_session` cookie value. The first non-empty one wins:
/// `env` (`$PASK_KAGI_SESSION`), `login` (the cookie saved by `pask login kagi`), the
/// config file, then `legacy` (the old `kagi_session` file's contents).
pub fn kagi_session(
    env: Option<String>,
    login: Option<String>,
    config: &Config,
    legacy: Option<String>,
) -> Option<String> {
    [env, login, config.kagi.session.clone(), legacy]
        .into_iter()
        .flatten()
        .map(|s| clean_cookie(&s, "kagi_session"))
        .find(|s| !s.is_empty())
}

/// Accepts the bare value, `name=value`, or a whole pasted `Cookie:` header.
fn clean_cookie(s: &str, name: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix("Cookie:").or_else(|| s.strip_prefix("cookie:")).unwrap_or(s).trim();
    if !s.contains('=') {
        return s.to_string();
    }
    s.split(';')
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn new_metaso_tid() -> String {
    crate::metaso::new_tid()
}

/// The browser cannot keep pask's visitor file; a fresh id per page is fine for the
/// web build, which does not call 秘塔 directly.
#[cfg(target_arch = "wasm32")]
fn new_metaso_tid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// pask's 秘塔 visitor id, kept in `metaso_tid` the way the page keeps its `tid` cookie.
pub fn metaso_tid() -> Result<String> {
    visitor_id("metaso_tid", new_metaso_tid)
}

/// A visitor id kept in `name` in the config directory: read it, or create it with `new`
/// on first use (mode 600), the way a site's page keeps its id in the browser.
pub fn visitor_id(name: &str, new: fn() -> String) -> Result<String> {
    let path = dir().join(name);
    match std::fs::read_to_string(&path) {
        Ok(s) if !s.trim().is_empty() => return Ok(s.trim().to_string()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
    }
    let id = new();
    std::fs::create_dir_all(dir()).with_context(|| format!("create {}", dir().display()))?;
    write_private(&path, format!("{id}\n").as_bytes())?;
    Ok(id)
}

/// What `pask login` saved for one channel: the site's cookies and the localStorage
/// values the channel needs. Kept in `sessions/<channel>.json`, mode 600.
#[derive(Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Session {
    /// A `Cookie` header with every cookie of the site.
    pub cookie: String,
    #[serde(default)]
    pub storage: BTreeMap<String, String>,
    /// Unix seconds.
    #[serde(default)]
    pub saved_at: u64,
}

impl Session {
    /// The value of cookie `name`.
    pub fn cookie_value(&self, name: &str) -> Option<String> {
        self.cookie
            .split(';')
            .filter_map(|kv| kv.trim().split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
            .filter(|v| !v.is_empty())
    }

    /// Sets cookie `name` to `value`, adding it if missing.
    pub fn set_cookie(&mut self, name: &str, value: &str) {
        let mut pairs: Vec<String> = self
            .cookie
            .split(';')
            .map(str::trim)
            .filter(|kv| !kv.is_empty() && kv.split_once('=').is_none_or(|(k, _)| k != name))
            .map(str::to_string)
            .collect();
        pairs.push(format!("{name}={value}"));
        self.cookie = pairs.join("; ");
    }
}

pub fn session_path(ch: Channel) -> PathBuf {
    dir().join("sessions").join(format!("{}.json", ch.id()))
}

/// The session `pask login` saved for `ch`, if any.
pub fn load_session(ch: Channel) -> Result<Option<Session>> {
    load_session_at(&session_path(ch))
}

fn load_session_at(path: &Path) -> Result<Option<Session>> {
    match std::fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).map(Some).with_context(|| format!("parse {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

/// Saves `s` for `ch` (mode 600), replacing the file in one step.
pub fn save_session(ch: Channel, s: &Session) -> Result<PathBuf> {
    let path = session_path(ch);
    save_session_at(&path, s)?;
    Ok(path)
}

fn save_session_at(path: &Path, s: &Session) -> Result<()> {
    let parent = path.parent().expect("sessions dir");
    create_private_dir(parent)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = parent.join(format!(".{name}.tmp"));
    write_private(&tmp, serde_json::to_string_pretty(s)?.as_bytes())?;
    std::fs::rename(&tmp, path).with_context(|| format!("write {}", path.display()))
}

/// Deletes the session `pask login` saved for `ch`. Returns whether there was one.
pub fn remove_session(ch: Channel) -> Result<bool> {
    remove_session_at(&session_path(ch))
}

fn remove_session_at(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("delete {}", path.display())),
    }
}

/// Creates `dir` and its parents; the last one is mode 700 on Unix.
pub fn create_private_dir(dir: &Path) -> Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir).with_context(|| format!("create {}", dir.display()))
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(path).with_context(|| format!("create {}", path.display()))?;
    std::io::Write::write_all(&mut f, bytes).with_context(|| format!("write {}", path.display()))
}

/// Reads the old `kagi_session` file, kept so existing setups go on working.
pub fn legacy_kagi_session() -> Result<Option<String>> {
    let path = dir().join("kagi_session");
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_example() {
        let c: Config = toml::from_str(
            r#"
            channels = ["qq", "kagi"]

            [kagi]
            session = "abc"

            [gpt]
            temporary = false

            [gemini]
            temporary = false
            "#,
        )
        .unwrap();
        assert!(c.channels == [Channel::Qq, Channel::Kagi]);
        assert_eq!(c.kagi.session.as_deref(), Some("abc"));
        assert!(!c.gpt.temporary && !c.gemini.temporary);
        let empty: Config = toml::from_str("").unwrap();
        assert!(empty.channels.is_empty() && empty.kagi.session.is_none());
        assert!(empty.gpt.temporary && empty.gemini.temporary, "temporary chats by default");
    }

    #[test]
    fn session_round_trips_with_private_files() {
        let tmp = std::env::temp_dir().join(format!("pask-test-{}", uuid::Uuid::new_v4()));
        let path = tmp.join("sessions").join("kimi.json");
        assert_eq!(load_session_at(&path).unwrap(), None);
        let s = Session {
            cookie: "a=1; uid=u2".into(),
            storage: [("refresh_token".to_string(), "r".to_string())].into(),
            saved_at: 7,
        };
        save_session_at(&path, &s).unwrap();
        assert_eq!(load_session_at(&path).unwrap(), Some(s));
        assert_eq!(load_session_at(&path).unwrap().unwrap().cookie_value("uid").as_deref(), Some("u2"));
        let mut c = Session { cookie: "a=1; t=old; b=2".into(), ..Default::default() };
        c.set_cookie("t", "new");
        c.set_cookie("n", "3");
        assert_eq!(c.cookie, "a=1; b=2; t=new; n=3");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            let dir = path.parent().unwrap();
            assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        assert!(remove_session_at(&path).unwrap());
        assert!(!remove_session_at(&path).unwrap());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_typos() {
        assert!(toml::from_str::<Config>("chanels = [\"qq\"]").is_err());
        assert!(toml::from_str::<Config>("[kagi]\nsesion = \"x\"").is_err());
        assert!(toml::from_str::<Config>("channels = [\"google\"]").is_err());
    }

    #[test]
    fn kagi_session_precedence_and_cleanup() {
        let cfg = |s: &str| Config { kagi: KagiConfig { session: Some(s.into()) }, ..Default::default() };
        let old = Some("old".to_string());
        assert_eq!(kagi_session(Some("env".into()), Some("login".into()), &cfg("file"), old).as_deref(), Some("env"));
        assert_eq!(kagi_session(None, Some("login".into()), &cfg("file"), None).as_deref(), Some("login"));
        assert_eq!(kagi_session(Some("  ".into()), None, &cfg("file"), None).as_deref(), Some("file"));
        let legacy = Some("kagi_session=old\n".to_string());
        assert_eq!(kagi_session(None, None, &Config::default(), legacy).as_deref(), Some("old"));
        assert_eq!(kagi_session(None, None, &cfg("Cookie: a=1; kagi_session=v; b=2"), None).as_deref(), Some("v"));
        // A pasted header without kagi_session is no session at all.
        assert_eq!(kagi_session(None, None, &cfg("a=1; b=2"), None), None);
    }
}
