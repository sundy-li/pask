//! `pask login <channel>`: opens a browser window on the site's login page, waits for the
//! user to log in, and saves the session for the channel.
//!
//! The browser (the system default when it is Chrome, Edge or Chromium) runs with pask's
//! own profile (`~/.config/pask/browser*`), apart from the user's everyday profile, and with the Chrome DevTools Protocol on a local port. pask
//! reads the site's cookies and localStorage over CDP once they show a login, saves them in
//! `sessions/<channel>.json`, and closes the window. The profile keeps the login, so a
//! later `pask login` for an expired session often finishes without typing anything.

#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use anyhow::Result;
#[cfg(not(target_arch = "wasm32"))]
use anyhow::{Context, anyhow, bail};
#[cfg(not(target_arch = "wasm32"))]
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
#[cfg(not(target_arch = "wasm32"))]
use serde_json::json;
#[cfg(not(target_arch = "wasm32"))]
use tokio_tungstenite::tungstenite::Message;

use crate::Channel;
use crate::config::{self, Session};

/// How `pask login` handles one channel's site.
pub struct Site {
    pub url: &'static str,
    /// Cookies of this domain and its subdomains are saved.
    pub domain: &'static str,
    /// URLs queried via Android CookieManager.getCookie(url) to capture all cookies
    /// (including HttpOnly cookies) across the channel's auth and app origins.
    pub cookie_urls: &'static [&'static str],
    /// localStorage keys saved from pages of `origin`.
    pub storage: &'static [&'static str],
    pub origin: &'static str,
    /// The login is done once all of these are present.
    pub need_cookies: &'static [&'static str],
    pub need_storage: &'static [&'static str],
    /// A further check on the cookies, for sites that also hand out guest sessions.
    pub logged_in: fn(&[(String, String)]) -> bool,
    /// JavaScript run in a page of `origin` once the cookies show a login, for values the
    /// page has to fetch. It evaluates to (a promise of) a JSON object of strings, which
    /// is saved along with the localStorage values.
    pub script: Option<&'static str>,
    /// Google refuses to sign in a browser that has a DevTools port open ("This browser or
    /// app may not be secure"). For sites that sign in with Google, the login happens in a
    /// plain window first; pask reads the cookies afterwards from the same profile.
    pub plain: bool,
}

fn any_session(_: &[(String, String)]) -> bool {
    true
}

/// ChatGPT's next-auth session cookie; a large one is split into `.0`, `.1`, ...
fn chatgpt_logged_in(cookies: &[(String, String)]) -> bool {
    cookies.iter().any(|(k, v)| k.starts_with("__Secure-next-auth.session-token") && !v.is_empty())
}

/// Saves the session's access token, which the page only gets from `/api/auth/session`.
const CHATGPT_SCRIPT: &str = "fetch('/api/auth/session').then(r => r.json()).then(s => \
     JSON.stringify(s.accessToken ? {access_token: s.accessToken} : {}))";

/// 智谱清言 gives every visitor a guest `chatglm_token`, whose JWT has `is_guest: true`; a
/// login replaces it with one that has no `is_guest` claim.
fn glm_logged_in(cookies: &[(String, String)]) -> bool {
    cookies
        .iter()
        .find(|(k, _)| k == "chatglm_token")
        .and_then(|(_, v)| jwt_claims(v))
        .is_some_and(|c| c["is_guest"] != true)
}

/// The claims of a JWT, without checking its signature.
pub fn jwt_claims(token: &str) -> Option<Value> {
    use base64::Engine as _;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The site `pask login` opens for `ch`, or `None` when the channel needs no login.
pub fn site(ch: Channel) -> Option<Site> {
    match ch {
        Channel::Kimi => Some(Site {
            url: "https://www.kimi.com/",
            domain: "kimi.com",
            cookie_urls: &["https://www.kimi.com/", "https://kimi.com/", "https://kimi.moonshot.cn/"],
            origin: "https://www.kimi.com",
            storage: &["access_token", "refresh_token"],
            need_cookies: &[],
            need_storage: &["access_token", "refresh_token"],
            logged_in: any_session,
            script: None,
            plain: false,
        }),
        Channel::Glm => Some(Site {
            url: "https://chatglm.cn/",
            domain: "chatglm.cn",
            cookie_urls: &["https://chatglm.cn/", "https://www.chatglm.cn/"],
            origin: "https://chatglm.cn",
            // The tokens are tied to the page's device id.
            storage: &["chatglm-deid"],
            need_cookies: &["chatglm_token", "chatglm_refresh_token"],
            need_storage: &["chatglm-deid"],
            logged_in: glm_logged_in,
            script: None,
            plain: false,
        }),
        Channel::Metaso => Some(Site {
            url: "https://metaso.cn/",
            domain: "metaso.cn",
            cookie_urls: &["https://metaso.cn/", "https://www.metaso.cn/"],
            origin: "https://metaso.cn",
            storage: &[],
            need_cookies: &["uid", "sid"],
            need_storage: &[],
            logged_in: any_session,
            script: None,
            plain: false,
        }),
        Channel::Kagi => Some(Site {
            url: "https://kagi.com/signin",
            domain: "kagi.com",
            cookie_urls: &["https://kagi.com/"],
            origin: "https://kagi.com",
            storage: &[],
            need_cookies: &["kagi_session"],
            need_storage: &[],
            logged_in: any_session,
            script: None,
            plain: false,
        }),
        Channel::Gpt => Some(Site {
            url: "https://chatgpt.com/auth/login",
            domain: "chatgpt.com",
            cookie_urls: &["https://chatgpt.com/", "https://auth.openai.com/"],
            origin: "https://chatgpt.com",
            storage: &[],
            need_cookies: &[],
            need_storage: &["access_token"],
            logged_in: chatgpt_logged_in,
            script: Some(CHATGPT_SCRIPT),
            plain: true,
        }),
        // Google's login cookies are on .google.com; all of them go with each request.
        Channel::Gemini => Some(Site {
            url: "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Fgemini.google.com%2Fapp",
            domain: "google.com",
            cookie_urls: &["https://gemini.google.com/", "https://accounts.google.com/", "https://google.com/"],
            origin: "https://gemini.google.com",
            storage: &[],
            need_cookies: &["__Secure-1PSID", "__Secure-1PSIDTS"],
            need_storage: &[],
            logged_in: any_session,
            script: None,
            plain: true,
        }),
        Channel::Doubao => Some(Site {
            url: "https://www.doubao.com/chat/",
            domain: "doubao.com",
            cookie_urls: &["https://www.doubao.com/", "https://doubao.com/"],
            origin: "https://www.doubao.com",
            storage: &[],
            need_cookies: &["sessionid"],
            need_storage: &[],
            logged_in: any_session,
            script: None,
            plain: false,
        }),
        Channel::Qq => None,
    }
}


/// Parses a `Cookie` header string (such as Android `CookieManager.getCookie(url)` or
/// `document.cookie`) into `(name, value)` pairs. Preserves `=` inside values (e.g. JWT/base64).
pub fn parse_cookie_header(header: &str) -> Vec<(String, String)> {
    header
        .split(';')
        .filter_map(|part| {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                return None;
            }
            let (k, v) = trimmed.split_once('=')?;
            let k = k.trim();
            let v = v.trim();
            if k.is_empty() {
                return None;
            }
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

/// Merges multiple `Cookie` header strings (e.g. from several origins of the same channel)
/// into a deduplicated list of `(name, value)` pairs in deterministic order. Non-empty later
/// values overwrite earlier ones with the same name.
pub fn merge_cookie_headers<'a>(headers: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for header in headers {
        for (k, v) in parse_cookie_header(header) {
            if let Some(existing) = out.iter_mut().find(|(ek, _)| *ek == k) {
                if !v.is_empty() {
                    existing.1 = v;
                }
            } else {
                out.push((k, v));
            }
        }
    }
    out
}

/// Formats `(name, value)` cookie pairs into a standard `Cookie` header string.
pub fn format_cookie_header(cookies: &[(String, String)]) -> String {
    cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Returns true when `cookies` satisfies `site.need_cookies` and `site.logged_in`.
pub fn cookies_ready(site: &Site, cookies: &[(String, String)]) -> bool {
    let has_needed = site.need_cookies.iter().all(|need| {
        cookies
            .iter()
            .any(|(k, v)| k == need && !v.is_empty())
    });
    has_needed && (site.logged_in)(cookies)
}

/// Returns true when `storage` contains every non-empty key required by `site.need_storage`.
pub fn storage_ready(site: &Site, storage: &std::collections::BTreeMap<String, String>) -> bool {
    site.need_storage
        .iter()
        .all(|need| storage.get(*need).is_some_and(|v| !v.is_empty()))
}

/// Builds a `Session` ready to be persisted with `config::save_session`.
pub fn build_session(
    cookies: &[(String, String)],
    storage: std::collections::BTreeMap<String, String>,
) -> Session {
    let saved_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Session {
        cookie: format_cookie_header(cookies),
        storage,
        saved_at,
    }
}

/// The hint shown when `ch` needs a login that is missing or expired.
pub fn hint(ch: Channel) -> String {
    let url = site(ch).map_or("", |s| s.url);
    format!("run `pask login {}` to log in (opens {url})", ch.id())
}

/// Runs `pask login <ch>`. `flag` is `--browser` (a name or a path), `configured` is
/// `[browser] path`.
#[cfg(not(target_arch = "wasm32"))]
pub async fn login(ch: Channel, flag: Option<&str>, configured: Option<&Path>) -> Result<()> {
    let Some(site) = site(ch) else {
        bail!("{} needs no login", ch.label());
    };
    #[cfg(target_os = "android")]
    {
        let _ = (site, flag, configured);
        bail!(
            "{} 需要在桌面端浏览器登录。Android 端可直接使用免登录渠道（元宝、秘塔、智谱、Kimi）",
            ch.label()
        );
    }
    #[cfg(not(target_os = "android"))]
    {
    let exe = find_browser(flag, configured)?;
    let profile = config::dir().join(profile_dir(&exe));
    config::create_private_dir(&profile)?;
    eprintln!("pask: opening {}", exe.display());
    let (mut window, wait) = if site.plain {
        // A pask window left open from an earlier login has the DevTools port; close it
        // so the plain window does not open inside it.
        if let Some(w) = Window::attach(&profile, "about:blank").await {
            w.close().await;
        }
        tokio::select! {
            r = plain_login(&exe, &profile, ch, &site) => r?,
            _ = tokio::signal::ctrl_c() => bail!("cancelled"),
        }
        eprintln!("pask: reading the {} login from the browser profile…", ch.label());
        (Window::open(&exe, &profile, site.origin)?, Duration::from_secs(60))
    } else {
        let w = match Window::attach(&profile, site.url).await {
            Some(w) => {
                eprintln!("pask: using the pask browser window that is already open");
                w
            }
            None => Window::open(&exe, &profile, site.url)?,
        };
        eprintln!(
            "pask: log in to {} in the browser window that just opened ({}). Waiting… (Ctrl-C to cancel)",
            ch.label(),
            site.url
        );
        (w, Duration::from_secs(15 * 60))
    };
    let r = tokio::select! {
        r = wait_for_login(&mut window, &site, wait) => r,
        _ = tokio::signal::ctrl_c() => Err(anyhow!("cancelled")),
    };
    let r = match r {
        Err(e) if site.plain && e.to_string().starts_with("gave up") => {
            Err(anyhow!("no {} login found in the browser profile; run `pask login {}` again", ch.label(), ch.id()))
        }
        r => r,
    };
    window.close().await;
    let session = r?;
    let path = config::save_session(ch, &session)?;
    eprintln!("pask: logged in to {}; saved {}", ch.label(), path.display());
    Ok(())
    }
}

/// Runs `pask logout <ch>`: forgets the saved session (the browser profile keeps its login).
pub fn logout(ch: Channel) -> Result<()> {
    if config::remove_session(ch)? {
        eprintln!("pask: removed the saved {} session", ch.label());
    } else {
        eprintln!("pask: no saved {} session", ch.label());
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
async fn wait_for_login(w: &mut Window, site: &Site, wait: Duration) -> Result<Session> {
    let deadline = Instant::now() + wait;
    loop {
        if w.exited() {
            bail!("the browser window was closed before the login finished");
        }
        if Instant::now() > deadline {
            bail!("gave up waiting for the login after {} minutes", wait.as_secs().div_ceil(60));
        }
        // Cookies come from the browser itself; reading localStorage means attaching to the
        // page, so wait with that until the cookies show a login (captchas may notice it).
        let cookies = w.cdp.cookies(site).await?;
        let has_cookies = site.need_cookies.iter().all(|n| cookies.iter().any(|(k, v)| k == n && !v.is_empty()))
            && (site.logged_in)(&cookies);
        let storage = if (site.storage.is_empty() && site.script.is_none()) || !has_cookies {
            Default::default()
        } else {
            w.cdp.storage(site).await?
        };
        let has_storage = site.need_storage.iter().all(|k| storage.get(*k).is_some_and(|v| !v.is_empty()));
        if has_cookies && has_storage {
            let cookie = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
            let saved_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            return Ok(Session { cookie, storage, saved_at });
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Opens `site.url` in a window without the DevTools port and waits until the user quits
/// the browser or presses Enter; then stops the browser cleanly so the profile has the
/// login on disk.
async fn plain_login(exe: &Path, profile: &Path, ch: Channel, site: &Site) -> Result<()> {
    let mut child = Command::new(exe)
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(["--no-first-run", "--no-default-browser-check", "--new-window", site.url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("start {}", exe.display()))?;
    eprintln!(
        "pask: log in to {} in the browser window that just opened ({}), then press Enter here \
         (or quit the browser). Ctrl-C cancels.",
        ch.label(),
        site.url
    );
    let enter = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = enter.clone();
    // Stdin at its end (not a terminal) never counts as Enter.
    std::thread::spawn(move || {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0) {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(15 * 60);
    loop {
        if !matches!(child.try_wait(), Ok(None)) {
            return Ok(());
        }
        if enter.load(std::sync::atomic::Ordering::Relaxed) || Instant::now() > deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    // SIGTERM makes Chromium quit cleanly and write its cookies.
    let _ = Command::new("kill").args(["-TERM", &child.id().to_string()]).status();
    for _ in 0..100 {
        if !matches!(child.try_wait(), Ok(None)) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
/// Browsers `pask login` can drive: name, macOS bundle id, app path, Linux command names.
/// ego lite is Chromium-based and takes the same `--user-data-dir` and
/// `--remote-debugging-port` flags.
const BROWSERS: [(&str, &str, &str, &[&str]); 4] = [
    ("chrome", "com.google.chrome", "Google Chrome.app/Contents/MacOS/Google Chrome", &["google-chrome", "google-chrome-stable"]),
    ("edge", "com.microsoft.edgemac", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge", &["microsoft-edge", "microsoft-edge-stable"]),
    ("chromium", "org.chromium.chromium", "Chromium.app/Contents/MacOS/Chromium", &["chromium", "chromium-browser"]),
    ("ego", "com.citrolabs.ego.lite", "ego lite.app/Contents/MacOS/ego lite", &[]),
];

#[cfg(not(target_arch = "wasm32"))]
/// The browser to open, the first of: `--browser` (a name from [`BROWSERS`] or a path),
/// `[browser] path`, the system default browser when it is one of [`BROWSERS`], and the
/// first of [`BROWSERS`] installed.
fn find_browser(flag: Option<&str>, configured: Option<&Path>) -> Result<PathBuf> {
    if let Some(f) = flag {
        if let Some(b) = BROWSERS.iter().find(|b| b.0.eq_ignore_ascii_case(f)) {
            return installed(b).ok_or_else(|| anyhow!("{} is not installed", b.0));
        }
        let p = PathBuf::from(f);
        if p.exists() {
            return Ok(p);
        }
        bail!("--browser {f}: not chrome, edge, chromium, ego or an existing path");
    }
    if let Some(p) = configured {
        if p.exists() {
            return Ok(p.to_path_buf());
        }
        bail!("[browser] path {} does not exist", p.display());
    }
    if let Some(id) = default_browser_id()
        && let Some(b) = BROWSERS.iter().find(|b| b.1 == id)
        && let Some(p) = installed(b)
    {
        return Ok(p);
    }
    BROWSERS
        .iter()
        .find_map(installed)
        .ok_or_else(|| anyhow!("no Chrome, Edge, Chromium or ego lite found; pass --browser or set [browser] path"))
}

#[cfg(not(target_arch = "wasm32"))]
fn installed(b: &(&str, &str, &str, &[&str])) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    for base in [PathBuf::from("/Applications"), home.join("Applications")] {
        let p = base.join(b.2);
        if p.exists() {
            return Some(p);
        }
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).flat_map(|d| b.3.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

#[cfg(not(target_arch = "wasm32"))]
/// The bundle id of the macOS default browser (the `https` handler), lowercased.
fn default_browser_id() -> Option<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let plist = home.join("Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist");
    let out = Command::new("plutil").args(["-convert", "json", "-o", "-"]).arg(plist).output().ok()?;
    https_handler(&serde_json::from_slice(&out.stdout).ok()?)
}

#[cfg(not(target_arch = "wasm32"))]
fn https_handler(launch_services: &Value) -> Option<String> {
    launch_services["LSHandlers"]
        .as_array()?
        .iter()
        .find(|h| h["LSHandlerURLScheme"] == "https")?["LSHandlerRoleAll"]
        .as_str()
        .map(str::to_ascii_lowercase)
}

#[cfg(not(target_arch = "wasm32"))]
/// pask's profile directory for `exe`. Chrome keeps the original `browser`; other browsers
/// get their own, since Chrome and Edge must not share a profile.
fn profile_dir(exe: &Path) -> String {
    let path = exe.to_string_lossy().to_ascii_lowercase();
    let name = BROWSERS
        .iter()
        .find(|b| path.ends_with(&b.2.to_ascii_lowercase()) || b.3.iter().any(|n| path.ends_with(&format!("/{n}"))))
        .map_or_else(
            || exe.file_stem().map_or_else(|| "other".into(), |s| s.to_string_lossy().to_ascii_lowercase().replace(' ', "-")),
            |b| b.0.to_string(),
        );
    if name == "chrome" { "browser".into() } else { format!("browser-{name}") }
}

#[cfg(not(target_arch = "wasm32"))]
/// A browser process with pask's profile, and a CDP connection to it.
struct Window {
    /// `None` when pask attached to a browser started by an earlier `pask login`.
    child: Option<Child>,
    cdp: Cdp,
}

#[cfg(not(target_arch = "wasm32"))]
impl Window {
    /// Attaches to the pask browser already running on `profile`, if any, and opens `url`
    /// in it. A login that failed earlier may have left it open, logged in.
    async fn attach(profile: &Path, url: &str) -> Option<Self> {
        let ws = devtools_url(&std::fs::read_to_string(profile.join("DevToolsActivePort")).ok()?)?;
        let mut w = Self { child: None, cdp: Cdp { url: ws, ..Default::default() } };
        w.cdp.call(None, "Target.createTarget", json!({"url": url})).await.ok()?;
        Some(w)
    }

    fn open(exe: &Path, profile: &Path, url: &str) -> Result<Self> {
        let port_file = profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&port_file);
        let child = Command::new(exe)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check", "--new-window", url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("start {}", exe.display()))?;
        let mut w = Self { child: Some(child), cdp: Cdp::default() };
        // Chrome writes its port and browser target path once it listens.
        let deadline = Instant::now() + Duration::from_secs(20);
        let ws = loop {
            if let Some(ws) = std::fs::read_to_string(&port_file).ok().as_deref().and_then(devtools_url) {
                break ws;
            }
            if w.exited() {
                bail!(
                    "the browser quit at once; is another pask login running? (profile {})",
                    profile.display()
                );
            }
            if Instant::now() > deadline {
                w.kill();
                bail!("the browser did not open its DevTools port");
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        w.cdp.url = ws;
        Ok(w)
    }

    /// Whether the browser quit. An attached browser counts as running; a closed one shows
    /// up as a CDP error instead.
    fn exited(&mut self) -> bool {
        self.child.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None)))
    }

    fn kill(&mut self) {
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Closes the browser cleanly so the profile keeps the login; kills it if that fails.
    async fn close(mut self) {
        if !self.exited() {
            let _ = tokio::time::timeout(Duration::from_secs(5), self.cdp.call(None, "Browser.close", json!({}))).await;
        }
        if self.child.is_none() {
            return;
        }
        for _ in 0..50 {
            if self.exited() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.kill();
    }
}

#[cfg(not(target_arch = "wasm32"))]
type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[cfg(not(target_arch = "wasm32"))]
/// A minimal CDP client: one request at a time, events ignored.
#[derive(Default)]
struct Cdp {
    url: String,
    ws: Option<Ws>,
    next_id: u64,
    /// Page target id → attached session id.
    sessions: Vec<(String, String)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Cdp {
    async fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        if self.ws.is_none() {
            let (ws, _) = tokio_tungstenite::connect_async(self.url.as_str()).await.context("connect to the browser")?;
            self.ws = Some(ws);
        }
        let ws = self.ws.as_mut().expect("connected above");
        self.next_id += 1;
        let id = self.next_id;
        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        ws.send(Message::text(msg.to_string())).await?;
        let reply = tokio::time::timeout(Duration::from_secs(15), async {
            while let Some(m) = ws.next().await {
                let Message::Text(t) = m? else { continue };
                let v: Value = serde_json::from_str(&t)?;
                if v["id"] == id {
                    return Ok(v);
                }
            }
            Err(anyhow!("the browser closed the DevTools connection"))
        })
        .await
        .map_err(|_| anyhow!("the browser did not answer {method}"))??;
        if let Some(e) = reply.get("error") {
            bail!("{method}: {}", e["message"].as_str().unwrap_or("error"));
        }
        Ok(reply["result"].clone())
    }

    /// Cookies of `domain` and its subdomains, as name/value pairs.
    /// The cookies of `site.domain` and its subdomains, as name/value pairs.
    ///
    /// `Storage.getCookies` reads them from the browser without touching a page. Edge can
    /// reject it ("Browser context management is not supported"); then pask asks a page
    /// of the site with `Network.getCookies`.
    async fn cookies(&mut self, site: &Site) -> Result<Vec<(String, String)>> {
        if let Ok(r) = self.call(None, "Storage.getCookies", json!({})).await {
            return Ok(cookies_for(&r["cookies"], site.domain));
        }
        let Some(session) = self.page_session(site).await? else {
            return Ok(vec![]);
        };
        let urls = json!([site.origin, site.url]);
        match self.call(Some(&session), "Network.getCookies", json!({"urls": urls})).await {
            Ok(r) => Ok(cookies_for(&r["cookies"], site.domain)),
            Err(_) => {
                self.sessions.retain(|(_, s)| *s != session);
                Ok(vec![])
            }
        }
    }

    /// A CDP session on the first open page of `site.origin`, attaching to it if needed.
    async fn page_session(&mut self, site: &Site) -> Result<Option<String>> {
        let targets = self.call(None, "Target.getTargets", json!({})).await?;
        let page = targets["targetInfos"].as_array().into_iter().flatten().find(|t| {
            t["type"] == "page" && t["url"].as_str().is_some_and(|u| u.starts_with(site.origin))
        });
        let Some(target) = page.and_then(|t| t["targetId"].as_str()).map(str::to_string) else {
            return Ok(None);
        };
        if let Some((_, s)) = self.sessions.iter().find(|(t, _)| *t == target) {
            return Ok(Some(s.clone()));
        }
        let r = self.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true})).await?;
        let s = r["sessionId"].as_str().ok_or_else(|| anyhow!("attachToTarget gave no session"))?.to_string();
        self.sessions.push((target, s.clone()));
        Ok(Some(s))
    }

    /// The `site.storage` localStorage values of the first open page of `site.origin`, and
    /// the values `site.script` gives there.
    async fn storage(&mut self, site: &Site) -> Result<std::collections::BTreeMap<String, String>> {
        let Some(session) = self.page_session(site).await? else {
            return Ok(Default::default());
        };
        let keys = serde_json::to_string(site.storage)?;
        let local = format!("Object.fromEntries({keys}.map(k => [k, localStorage.getItem(k)]).filter(e => e[1]))");
        let expr = match site.script {
            Some(s) => format!("Promise.resolve({s}).then(j => JSON.stringify({{...{local}, ...JSON.parse(j)}}))"),
            None => format!("JSON.stringify({local})"),
        };
        let params = json!({"expression": expr, "returnByValue": true, "awaitPromise": true});
        let r = match self.call(Some(&session), "Runtime.evaluate", params).await {
            Ok(r) => r,
            // The page navigated or closed; attach again next time.
            Err(_) => {
                self.sessions.retain(|(_, s)| *s != session);
                return Ok(Default::default());
            }
        };
        Ok(serde_json::from_str(r["result"]["value"].as_str().unwrap_or("{}")).unwrap_or_default())
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The browser websocket URL from a `DevToolsActivePort` file (port, then path).
fn devtools_url(port_file: &str) -> Option<String> {
    let (port, path) = port_file.split_once('\n')?;
    let (port, path) = (port.trim(), path.trim());
    (!port.is_empty() && path.starts_with('/')).then(|| format!("ws://127.0.0.1:{port}{path}"))
}

#[cfg(not(target_arch = "wasm32"))]
/// Name/value pairs of the cookies in a `Storage.getCookies` result that belong to `domain`.
fn cookies_for(cookies: &Value, domain: &str) -> Vec<(String, String)> {
    cookies
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            let d = c["domain"].as_str().unwrap_or_default().trim_start_matches('.');
            d == domain || d.ends_with(&format!(".{domain}"))
        })
        .filter_map(|c| Some((c["name"].as_str()?.to_string(), c["value"].as_str()?.to_string())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_sites_cookies() {
        let cookies = json!([
            {"name": "uid", "value": "1", "domain": "metaso.cn"},
            {"name": "sid", "value": "2", "domain": ".metaso.cn"},
            {"name": "x", "value": "3", "domain": "static.metaso.cn"},
            {"name": "y", "value": "4", "domain": "notmetaso.cn"},
            {"name": "z", "value": "5", "domain": ".kimi.com"},
        ]);
        let names: Vec<String> = cookies_for(&cookies, "metaso.cn").into_iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["uid", "sid", "x"]);
    }

    #[test]
    fn every_login_channel_has_a_site() {
        for ch in [Channel::Kimi, Channel::Metaso, Channel::Kagi, Channel::Glm, Channel::Gpt, Channel::Gemini, Channel::Doubao] {
            let s = site(ch).unwrap();
            assert!(s.url.starts_with(s.origin) || s.url.contains(s.domain));
            assert!(!s.need_cookies.is_empty() || !s.need_storage.is_empty());
            assert!(s.need_storage.iter().all(|k| s.storage.contains(k) || s.script.is_some()));
            assert!(hint(ch).contains(&format!("pask login {}", ch.id())));
        }
        assert!(site(Channel::Qq).is_none());
    }

    #[test]
    fn reads_the_devtools_port_file() {
        assert_eq!(
            devtools_url("57877\n/devtools/browser/ab-cd\n").as_deref(),
            Some("ws://127.0.0.1:57877/devtools/browser/ab-cd")
        );
        assert_eq!(devtools_url("57877\n"), None);
        assert_eq!(devtools_url(""), None);
    }

    #[test]
    fn picks_profiles_and_the_default_browser() {
        let edge = Path::new("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge");
        assert_eq!(profile_dir(edge), "browser-edge");
        assert_eq!(profile_dir(Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")), "browser");
        assert_eq!(profile_dir(Path::new("/usr/bin/chromium-browser")), "browser-chromium");
        assert_eq!(profile_dir(Path::new("/opt/Brave Browser")), "browser-brave-browser");
        assert_eq!(profile_dir(Path::new("/Applications/ego lite.app/Contents/MacOS/ego lite")), "browser-ego");
        let ls = json!({"LSHandlers": [
            {"LSHandlerURLScheme": "mailto", "LSHandlerRoleAll": "com.apple.mail"},
            {"LSHandlerURLScheme": "https", "LSHandlerRoleAll": "com.microsoft.EdgeMac"},
        ]});
        assert_eq!(https_handler(&ls).as_deref(), Some("com.microsoft.edgemac"));
        assert_eq!(https_handler(&json!({})), None);
        assert!(find_browser(Some("netscape"), None).is_err());
    }

    #[test]
    fn glm_guest_tokens_are_not_a_login() {
        // Payloads {"is_guest":true} (a guest) and {"type":"access"} (logged in: no is_guest).
        let token = |p: &str| vec![("chatglm_token".to_string(), format!("e30.{p}.s"))];
        assert!(!glm_logged_in(&token("eyJpc19ndWVzdCI6dHJ1ZX0")));
        assert!(glm_logged_in(&token("eyJ0eXBlIjoiYWNjZXNzIn0")));
        assert!(!glm_logged_in(&token("not-base64!")), "an unreadable token is no login");
        assert!(!glm_logged_in(&[]));
    }
}


#[cfg(test)]
mod webview_cookie_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn parse_cookie_header_preserves_equals_in_values() {
        let parsed = parse_cookie_header(" sessionid=abc==; kagi_session=tok=123 ; empty=; =bad ; ; ");
        assert_eq!(
            parsed,
            vec![
                ("sessionid".to_string(), "abc==".to_string()),
                ("kagi_session".to_string(), "tok=123".to_string()),
                ("empty".to_string(), "".to_string()),
            ]
        );
    }

    #[test]
    fn merge_cookie_headers_deduplicates_across_origins() {
        let merged = merge_cookie_headers([
            "__Secure-1PSID=aaa; SID=old",
            "__Secure-1PSIDTS=bbb; SID=new; __Secure-1PSID=",
        ]);
        assert_eq!(
            merged,
            vec![
                ("__Secure-1PSID".to_string(), "aaa".to_string()),
                ("SID".to_string(), "new".to_string()),
                ("__Secure-1PSIDTS".to_string(), "bbb".to_string()),
            ]
        );
        assert_eq!(
            format_cookie_header(&merged),
            "__Secure-1PSID=aaa; SID=new; __Secure-1PSIDTS=bbb"
        );
    }

    #[test]
    fn cookies_ready_validates_doubao_gemini_and_chatgpt() {
        let doubao = site(Channel::Doubao).unwrap();
        assert!(!cookies_ready(&doubao, &[]));
        assert!(cookies_ready(&doubao, &[("sessionid".into(), "s123".into())]));

        let gemini = site(Channel::Gemini).unwrap();
        assert!(!cookies_ready(&gemini, &[("__Secure-1PSID".into(), "a".into())]));
        assert!(cookies_ready(
            &gemini,
            &[
                ("__Secure-1PSID".into(), "a".into()),
                ("__Secure-1PSIDTS".into(), "b".into()),
            ]
        ));

        let gpt = site(Channel::Gpt).unwrap();
        assert!(!cookies_ready(&gpt, &[("other".into(), "x".into())]));
        assert!(cookies_ready(
            &gpt,
            &[("__Secure-next-auth.session-token.0".into(), "part0".into())]
        ));
    }

    #[test]
    fn storage_ready_and_build_session() {
        let kimi = site(Channel::Kimi).unwrap();
        let mut st = BTreeMap::new();
        assert!(!storage_ready(&kimi, &st));
        st.insert("access_token".into(), "a".into());
        assert!(!storage_ready(&kimi, &st));
        st.insert("refresh_token".into(), "r".into());
        assert!(storage_ready(&kimi, &st));

        let sess = build_session(&[("uid".into(), "42".into())], st);
        assert_eq!(sess.cookie, "uid=42");
        assert_eq!(sess.storage.get("access_token").map(String::as_str), Some("a"));
        assert!(sess.saved_at > 0);
    }
}
