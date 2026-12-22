//! `pask login <channel>`: opens a browser window on the site's login page, waits for the
//! user to log in, and saves the session for the channel.
//!
//! The browser runs with pask's own profile (`~/.config/pask/browser`), apart from the
//! user's everyday browser, and with the Chrome DevTools Protocol on a local port. pask
//! reads the site's cookies and localStorage over CDP once they show a login, saves them in
//! `sessions/<channel>.json`, and closes the window. The profile keeps the login, so a
//! later `pask login` for an expired session often finishes without typing anything.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::Channel;
use crate::config::{self, Session};

/// How `pask login` handles one channel's site.
pub struct Site {
    pub url: &'static str,
    /// Cookies of this domain and its subdomains are saved.
    pub domain: &'static str,
    /// localStorage keys saved from pages of `origin`.
    pub storage: &'static [&'static str],
    pub origin: &'static str,
    /// The login is done once all of these are present.
    pub need_cookies: &'static [&'static str],
    pub need_storage: &'static [&'static str],
    /// A further check on the cookies, for sites that also hand out guest sessions.
    pub logged_in: fn(&[(String, String)]) -> bool,
}

fn any_session(_: &[(String, String)]) -> bool {
    true
}

/// 智谱清言 gives every visitor a guest `chatglm_token`; a login replaces it with one
/// whose JWT has `is_guest: false`.
fn glm_logged_in(cookies: &[(String, String)]) -> bool {
    cookies
        .iter()
        .find(|(k, _)| k == "chatglm_token")
        .and_then(|(_, v)| jwt_claims(v))
        .is_some_and(|c| c["is_guest"] == false)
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
            origin: "https://www.kimi.com",
            storage: &["access_token", "refresh_token"],
            need_cookies: &[],
            need_storage: &["access_token", "refresh_token"],
            logged_in: any_session,
        }),
        Channel::Glm => Some(Site {
            url: "https://chatglm.cn/",
            domain: "chatglm.cn",
            origin: "https://chatglm.cn",
            // The tokens are tied to the page's device id.
            storage: &["chatglm-deid"],
            need_cookies: &["chatglm_token", "chatglm_refresh_token"],
            need_storage: &["chatglm-deid"],
            logged_in: glm_logged_in,
        }),
        Channel::Metaso => Some(Site {
            url: "https://metaso.cn/",
            domain: "metaso.cn",
            origin: "https://metaso.cn",
            storage: &[],
            need_cookies: &["uid", "sid"],
            need_storage: &[],
            logged_in: any_session,
        }),
        Channel::Kagi => Some(Site {
            url: "https://kagi.com/signin",
            domain: "kagi.com",
            origin: "https://kagi.com",
            storage: &[],
            need_cookies: &["kagi_session"],
            need_storage: &[],
            logged_in: any_session,
        }),
        Channel::Qq => None,
    }
}

/// The hint shown when `ch` needs a login that is missing or expired.
pub fn hint(ch: Channel) -> String {
    let url = site(ch).map_or("", |s| s.url);
    format!("run `pask login {}` to log in (opens {url})", ch.id())
}

/// Runs `pask login <ch>`.
pub async fn login(ch: Channel, browser: Option<&Path>) -> Result<()> {
    let Some(site) = site(ch) else {
        bail!("{} needs no login", ch.label());
    };
    let exe = find_browser(browser)?;
    let profile = config::dir().join("browser");
    config::create_private_dir(&profile)?;
    let mut window = Window::open(&exe, &profile, site.url)?;
    eprintln!(
        "pask: log in to {} in the browser window that just opened ({}). Waiting… (Ctrl-C to cancel)",
        ch.label(),
        site.url
    );
    let r = tokio::select! {
        r = wait_for_login(&mut window, &site) => r,
        _ = tokio::signal::ctrl_c() => Err(anyhow!("cancelled")),
    };
    window.close().await;
    let session = r?;
    let path = config::save_session(ch, &session)?;
    eprintln!("pask: logged in to {}; saved {}", ch.label(), path.display());
    Ok(())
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

async fn wait_for_login(w: &mut Window, site: &Site) -> Result<Session> {
    let deadline = Instant::now() + Duration::from_secs(15 * 60);
    loop {
        if w.exited() {
            bail!("the browser window was closed before the login finished");
        }
        if Instant::now() > deadline {
            bail!("gave up waiting for the login after 15 minutes");
        }
        let cookies = w.cdp.cookies(site.domain).await?;
        let storage = if site.storage.is_empty() { Default::default() } else { w.cdp.storage(site).await? };
        let has_cookies = site.need_cookies.iter().all(|n| cookies.iter().any(|(k, v)| k == n && !v.is_empty()));
        let has_storage = site.need_storage.iter().all(|k| storage.get(*k).is_some_and(|v| !v.is_empty()));
        if has_cookies && has_storage && (site.logged_in)(&cookies) {
            let cookie = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
            let saved_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            return Ok(Session { cookie, storage, saved_at });
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

/// Chrome, Edge or Chromium: `configured`, or the first one installed.
fn find_browser(configured: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = configured {
        if p.exists() {
            return Ok(p.to_path_buf());
        }
        bail!("[browser] path {} does not exist", p.display());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let apps = [
        "Google Chrome.app/Contents/MacOS/Google Chrome",
        "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "Chromium.app/Contents/MacOS/Chromium",
    ];
    for base in [PathBuf::from("/Applications"), home.join("Applications")] {
        for app in apps {
            let p = base.join(app);
            if p.exists() {
                return Ok(p);
            }
        }
    }
    let names = ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge"];
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        for n in names {
            let p = dir.join(n);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    bail!("no Chrome, Edge or Chromium found; set [browser] path in the config file")
}

/// A browser process with pask's profile, and a CDP connection to it.
struct Window {
    child: Child,
    cdp: Cdp,
}

impl Window {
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
        let mut w = Self { child, cdp: Cdp::default() };
        // Chrome writes its port and browser target path once it listens.
        let deadline = Instant::now() + Duration::from_secs(20);
        let ws = loop {
            if let Ok(s) = std::fs::read_to_string(&port_file)
                && let Some((port, path)) = s.split_once('\n')
                && !path.trim().is_empty()
            {
                break format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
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

    fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Closes the browser cleanly so the profile keeps the login; kills it if that fails.
    async fn close(mut self) {
        if !self.exited() {
            let _ = tokio::time::timeout(Duration::from_secs(5), self.cdp.call(None, "Browser.close", json!({}))).await;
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

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A minimal CDP client: one request at a time, events ignored.
#[derive(Default)]
struct Cdp {
    url: String,
    ws: Option<Ws>,
    next_id: u64,
    /// Page target id → attached session id.
    sessions: Vec<(String, String)>,
}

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
    async fn cookies(&mut self, domain: &str) -> Result<Vec<(String, String)>> {
        let r = self.call(None, "Storage.getCookies", json!({})).await?;
        Ok(cookies_for(&r["cookies"], domain))
    }

    /// The `site.storage` localStorage values of the first open page of `site.origin`.
    async fn storage(&mut self, site: &Site) -> Result<std::collections::BTreeMap<String, String>> {
        let targets = self.call(None, "Target.getTargets", json!({})).await?;
        let page = targets["targetInfos"].as_array().into_iter().flatten().find(|t| {
            t["type"] == "page" && t["url"].as_str().is_some_and(|u| u.starts_with(site.origin))
        });
        let Some(target) = page.and_then(|t| t["targetId"].as_str()).map(str::to_string) else {
            return Ok(Default::default());
        };
        let session = match self.sessions.iter().find(|(t, _)| *t == target) {
            Some((_, s)) => s.clone(),
            None => {
                let r = self.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true})).await?;
                let s = r["sessionId"].as_str().ok_or_else(|| anyhow!("attachToTarget gave no session"))?.to_string();
                self.sessions.push((target, s.clone()));
                s
            }
        };
        let keys = serde_json::to_string(site.storage)?;
        let expr = format!(
            "JSON.stringify(Object.fromEntries({keys}.map(k => [k, localStorage.getItem(k)]).filter(e => e[1])))"
        );
        let r = match self.call(Some(&session), "Runtime.evaluate", json!({"expression": expr, "returnByValue": true})).await {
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
        for ch in [Channel::Kimi, Channel::Metaso, Channel::Kagi, Channel::Glm] {
            let s = site(ch).unwrap();
            assert!(s.url.starts_with(s.origin) || s.url.contains(s.domain));
            assert!(!s.need_cookies.is_empty() || !s.need_storage.is_empty());
            assert!(s.need_storage.iter().all(|k| s.storage.contains(k)));
            assert!(hint(ch).contains(&format!("pask login {}", ch.id())));
        }
        assert!(site(Channel::Qq).is_none());
    }

    #[test]
    fn glm_guest_tokens_are_not_a_login() {
        // Payloads {"is_guest":true} and {"is_guest":false}.
        let guest = vec![("chatglm_token".to_string(), "e30.eyJpc19ndWVzdCI6dHJ1ZX0.s".to_string())];
        let user = vec![("chatglm_token".to_string(), "e30.eyJpc19ndWVzdCI6ZmFsc2V9.s".to_string())];
        assert!(!glm_logged_in(&guest));
        assert!(glm_logged_in(&user));
        assert!(!glm_logged_in(&[]));
    }
}
