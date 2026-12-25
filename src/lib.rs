#[cfg(not(target_arch = "wasm32"))]
pub mod chatglm;
#[cfg(not(target_arch = "wasm32"))]
pub mod chatgpt;
pub mod config;
#[cfg(not(target_arch = "wasm32"))]
pub mod doubao;
#[cfg(not(target_arch = "wasm32"))]
pub mod gemini;
#[cfg(not(target_arch = "wasm32"))]
pub mod kagi;
#[cfg(not(target_arch = "wasm32"))]
pub mod kimi;
pub mod login;
#[cfg(not(target_arch = "wasm32"))]
pub mod markdown;
#[cfg(not(target_arch = "wasm32"))]
pub mod metaso;
pub mod output;
#[cfg(not(target_arch = "wasm32"))]
pub mod syntax;
#[cfg(not(target_arch = "wasm32"))]
pub mod tui;
#[cfg(not(target_arch = "wasm32"))]
pub mod yuanbao;

#[cfg(not(target_arch = "wasm32"))]
use std::future::Future;
#[cfg(not(target_arch = "wasm32"))]
use std::pin::Pin;

#[cfg(not(target_arch = "wasm32"))]
use anyhow::{Context, Result};
use clap::ValueEnum;
#[cfg(not(target_arch = "wasm32"))]
use futures_util::stream::FuturesUnordered;

#[cfg(not(target_arch = "wasm32"))]
use chatglm::Chatglm;
#[cfg(not(target_arch = "wasm32"))]
use chatgpt::Chatgpt;
#[cfg(not(target_arch = "wasm32"))]
use doubao::Doubao;
#[cfg(not(target_arch = "wasm32"))]
use gemini::Gemini;
#[cfg(not(target_arch = "wasm32"))]
use kagi::Kagi;
#[cfg(not(target_arch = "wasm32"))]
use kimi::Kimi;
#[cfg(not(target_arch = "wasm32"))]
use metaso::Metaso;
#[cfg(not(target_arch = "wasm32"))]
use yuanbao::Yuanbao;

pub const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36";

/// One channel's answer to one question.
#[derive(Default, Clone, Debug)]
pub struct Answer {
    /// Markdown text.
    pub text: String,
    /// Suggested follow-up questions.
    pub related: Vec<String>,
    /// Numbered source list, if the channel gives one.
    pub sources: Option<String>,
}

/// An image attached to a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// File name, as the sites show it; its extension gives the format.
    pub name: String,
    pub bytes: Vec<u8>,
}

impl Image {
    /// The file extension in lowercase (`png`), `jpg` when there is none.
    pub fn ext(&self) -> String {
        match self.name.rsplit_once('.') {
            Some((_, e)) if !e.is_empty() => e.to_ascii_lowercase(),
            _ => "jpg".into(),
        }
    }

    /// The MIME type from the extension.
    pub fn mime(&self) -> &'static str {
        match self.ext().as_str() {
            "png" => "image/png",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "heic" => "image/heic",
            "bmp" => "image/bmp",
            _ => "image/jpeg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueEnum, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Channel {
    /// 元宝搜索 AI mode (so.qq.com)
    Qq,
    /// 秘塔 AI 搜索 (metaso.cn)
    Metaso,
    /// 智谱清言 (chatglm.cn), with web search; a guest for a few answers, then `pask login glm`
    Glm,
    /// Kimi (kimi.com), needs `pask login kimi`
    Kimi,
    /// Kagi Quick Answer, follow-ups in Kagi Assistant (needs a kagi_session)
    Kagi,
    /// ChatGPT (chatgpt.com), needs `pask login gpt`
    Gpt,
    /// Gemini (gemini.google.com), as a guest or with `pask login gemini`
    Gemini,
    /// 豆包 (doubao.com), needs `pask login doubao`
    Doubao,
}

impl Channel {
    /// All supported channels in display order.
    pub const ALL: &'static [Channel] = &[
        Channel::Qq,
        Channel::Metaso,
        Channel::Glm,
        Channel::Kimi,
        Channel::Kagi,
        Channel::Gpt,
        Channel::Gemini,
        Channel::Doubao,
    ];

    /// The name used on the command line and in JSON output.
    pub fn id(self) -> &'static str {
        match self {
            Channel::Qq => "qq",
            Channel::Metaso => "metaso",
            Channel::Glm => "glm",
            Channel::Kimi => "kimi",
            Channel::Kagi => "kagi",
            Channel::Gpt => "gpt",
            Channel::Gemini => "gemini",
            Channel::Doubao => "doubao",
        }
    }

    /// The name shown above an answer.
    pub fn label(self) -> &'static str {
        match self {
            Channel::Qq => "元宝",
            Channel::Metaso => "秘塔",
            Channel::Glm => "智谱",
            Channel::Kimi => "Kimi",
            Channel::Kagi => "Kagi",
            Channel::Gpt => "ChatGPT",
            Channel::Gemini => "Gemini",
            Channel::Doubao => "豆包",
        }
    }

    /// Whether this channel supports browser login via `pask login <channel>`.
    pub fn supports_login(self) -> bool {
        login::site(self).is_some()
    }

    /// Whether this channel requires a saved login/session before answering.
    pub fn requires_login(self) -> bool {
        matches!(self, Channel::Kimi | Channel::Kagi | Channel::Gpt | Channel::Doubao)
    }

    /// Whether this channel can take images with a question.
    pub fn supports_images(self) -> bool {
        matches!(self, Channel::Doubao)
    }
}

/// Login state of a channel on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginState {
    /// No login needed (e.g. 元宝).
    NoLoginNeeded,
    /// Logged in with a saved session (or configured Kagi/Metaso cookie).
    LoggedIn,
    /// Works as a guest without logging in, though login unlocks higher limits.
    Guest,
    /// Requires login before it can answer.
    NeedsLogin,
}

/// Checks the current saved login state of `ch` without making network requests.
pub fn channel_login_status(ch: Channel, cfg: &config::Config) -> LoginState {
    if ch == Channel::Qq {
        return LoginState::NoLoginNeeded;
    }
    if ch == Channel::Kagi {
        let kagi_login = config::load_session(Channel::Kagi).ok().flatten().and_then(|s| s.cookie_value("kagi_session"));
        let legacy = config::legacy_kagi_session().ok().flatten();
        let has = config::kagi_session(std::env::var("PASK_KAGI_SESSION").ok(), kagi_login, cfg, legacy).is_some();
        return if has { LoginState::LoggedIn } else { LoginState::NeedsLogin };
    }
    let has_session = config::load_session(ch).ok().flatten().is_some();
    if has_session {
        return LoginState::LoggedIn;
    }
    if ch == Channel::Metaso && cfg.metaso.cookie.as_deref().is_some_and(|c| !c.trim().is_empty()) {
        return LoginState::LoggedIn;
    }
    if ch.requires_login() { LoginState::NeedsLogin } else { LoginState::Guest }
}

#[cfg(not(target_arch = "wasm32"))]
pub type Pending<'a> = Pin<Box<dyn Future<Output = (Channel, Result<Answer>)> + 'a>>;

#[cfg(not(target_arch = "wasm32"))]
/// Connects one channel into `clients`.
pub async fn connect_channel(
    clients: &mut Clients,
    ch: Channel,
    saved: Option<&serde_json::Value>,
    cfg: &config::Config,
    cfg_path: Option<&std::path::Path>,
    kagi_session: Option<&str>,
) -> Result<()> {
    clients.failed.retain(|(c, _)| *c != ch);
    match ch {
        Channel::Qq => {
            clients.qq = Some(match saved {
                Some(s) => Yuanbao::resume(s)?,
                None => Yuanbao::connect().await.context("connect 元宝")?,
            });
        }
        Channel::Metaso => {
            // A `pask login metaso` session wins over `[metaso] cookie`.
            let login = config::load_session(Channel::Metaso)?.map(|s| s.cookie);
            let configured = login.as_deref().or(cfg.metaso.cookie.as_deref());
            let cookie = metaso::cookie_with_tid(configured, &config::metaso_tid()?);
            let m = Metaso::connect(cookie, login.is_some(), saved).await.context("connect 秘塔")?;
            clients.metaso = Some(m);
        }
        Channel::Glm => {
            let device = config::visitor_id("chatglm_device_id", chatglm::new_device_id)?;
            let login = config::load_session(Channel::Glm)?;
            clients.glm = Some(Chatglm::connect(device, login, saved).await.context("connect 智谱清言")?);
        }
        Channel::Kimi => {
            let Some(session) = config::load_session(Channel::Kimi)? else {
                anyhow::bail!("not logged in to Kimi; {}", login::hint(Channel::Kimi));
            };
            clients.kimi = Some(Kimi::connect(session, saved).await?);
        }
        Channel::Kagi => {
            let Some(s) = kagi_session else {
                let file = cfg_path.map_or_else(|| config::dir().join("config.toml"), std::path::Path::to_path_buf);
                anyhow::bail!(
                    "no Kagi session; {}, or set [kagi] session in {}",
                    login::hint(Channel::Kagi),
                    file.display()
                );
            };
            clients.kagi = Some(match saved {
                Some(st) => Kagi::resume(s, st)?,
                None => Kagi::new(s)?,
            });
        }
        Channel::Gpt => {
            let Some(session) = config::load_session(Channel::Gpt)? else {
                anyhow::bail!("not logged in to ChatGPT; {}", login::hint(Channel::Gpt));
            };
            clients.gpt = Some(Chatgpt::connect(session, cfg.gpt.temporary, saved).await?);
        }
        Channel::Gemini => {
            let login = config::load_session(Channel::Gemini)?;
            clients.gemini = Some(Gemini::connect(login, cfg.gemini.temporary, saved).await?);
        }
        Channel::Doubao => {
            let Some(session) = config::load_session(Channel::Doubao)? else {
                anyhow::bail!("not logged in to 豆包; {}", login::hint(Channel::Doubao));
            };
            clients.doubao = Some(Doubao::connect(session, saved)?);
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
/// The connected channels of a run; `None` for channels not asked.
#[derive(Default)]
pub struct Clients {
    pub qq: Option<Yuanbao>,
    pub metaso: Option<Metaso>,
    pub glm: Option<Chatglm>,
    pub kimi: Option<Kimi>,
    pub kagi: Option<Kagi>,
    pub gpt: Option<Chatgpt>,
    pub gemini: Option<Gemini>,
    pub doubao: Option<Doubao>,
    /// Channels that could not connect, and why.
    pub failed: Vec<(Channel, String)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Clients {
    /// Whether `ch` is currently connected.
    pub fn is_connected(&self, ch: Channel) -> bool {
        match ch {
            Channel::Qq => self.qq.is_some(),
            Channel::Metaso => self.metaso.is_some(),
            Channel::Glm => self.glm.is_some(),
            Channel::Kimi => self.kimi.is_some(),
            Channel::Kagi => self.kagi.is_some(),
            Channel::Gpt => self.gpt.is_some(),
            Channel::Gemini => self.gemini.is_some(),
            Channel::Doubao => self.doubao.is_some(),
        }
    }

    /// Drops any existing connection or failure for `ch` so the next turn reconnects it.
    pub fn disconnect(&mut self, ch: Channel) {
        self.failed.retain(|(c, _)| *c != ch);
        match ch {
            Channel::Qq => self.qq = None,
            Channel::Metaso => self.metaso = None,
            Channel::Glm => self.glm = None,
            Channel::Kimi => self.kimi = None,
            Channel::Kagi => self.kagi = None,
            Channel::Gpt => self.gpt = None,
            Channel::Gemini => self.gemini = None,
            Channel::Doubao => self.doubao = None,
        }
    }

    /// The channels asked, connected or not, in display order.
    pub fn channels(&self) -> Vec<Channel> {
        Channel::value_variants()
            .iter()
            .copied()
            .filter(|&ch| self.is_connected(ch) || self.failed.iter().any(|(c, _)| *c == ch))
            .collect()
    }

    /// Starts a new conversation on every channel.
    pub fn reset(&mut self) {
        self.qq.iter_mut().for_each(Yuanbao::reset);
        self.metaso.iter_mut().for_each(Metaso::reset);
        self.glm.iter_mut().for_each(Chatglm::reset);
        self.kimi.iter_mut().for_each(Kimi::reset);
        self.kagi.iter_mut().for_each(Kagi::reset);
        self.gpt.iter_mut().for_each(Chatgpt::reset);
        self.gemini.iter_mut().for_each(Gemini::reset);
        self.doubao.iter_mut().for_each(Doubao::reset);
    }

    /// Each channel's conversation state, for `--resume`.
    pub fn state(&self) -> serde_json::Value {
        let mut m = serde_json::Map::new();
        if let Some(c) = &self.qq {
            m.insert("qq".into(), c.state());
        }
        if let Some(c) = &self.metaso {
            m.insert("metaso".into(), c.state());
        }
        if let Some(c) = &self.glm {
            m.insert("glm".into(), c.state());
        }
        if let Some(c) = &self.kimi {
            m.insert("kimi".into(), c.state());
        }
        if let Some(c) = &self.kagi {
            m.insert("kagi".into(), c.state());
        }
        if let Some(c) = &self.gpt {
            m.insert("gpt".into(), c.state());
        }
        if let Some(c) = &self.gemini {
            m.insert("gemini".into(), c.state());
        }
        if let Some(c) = &self.doubao {
            m.insert("doubao".into(), c.state());
        }
        m.into()
    }

    /// Starts asking `q` (with `images`) on every channel, or only on `only`. Each future
    /// yields one channel's answer; text goes to `on_delta` as it arrives.
    pub fn ask_each<'a>(
        &'a mut self,
        q: &'a str,
        images: &'a [Image],
        on_delta: &'a dyn Fn(Channel, &str),
        only: Option<Channel>,
    ) -> FuturesUnordered<Pending<'a>> {
        let selected: Vec<Channel> = match only {
            Some(ch) => vec![ch],
            None => Channel::ALL.to_vec(),
        };
        self.ask_selected(q, images, on_delta, &selected)
    }

    /// Starts asking `q` (with `images`) on the channels in `selected`. Channels that
    /// cannot take images answer with an error instead of the question without them.
    pub fn ask_selected<'a>(
        &'a mut self,
        q: &'a str,
        images: &'a [Image],
        on_delta: &'a dyn Fn(Channel, &str),
        selected: &[Channel],
    ) -> FuturesUnordered<Pending<'a>> {
        let tasks: FuturesUnordered<Pending> = FuturesUnordered::new();
        let asked = |ch: Channel| selected.contains(&ch) && (images.is_empty() || ch.supports_images());
        // Channels asked with images they cannot take, worked out before the borrows below.
        let refused: Vec<Channel> = if images.is_empty() {
            Vec::new()
        } else {
            self.channels().into_iter().filter(|ch| selected.contains(ch) && !ch.supports_images()).collect()
        };
        for ch in refused {
            let why = format!("{} 暂不支持图片，图片目前只能发给豆包", ch.label());
            tasks.push(Box::pin(async move { (ch, Err(anyhow::anyhow!(why))) }));
        }
        if let Some(c) = self.qq.as_mut().filter(|_| asked(Channel::Qq)) {
            let ch = Channel::Qq;
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        if let Some(c) = self.metaso.as_mut().filter(|_| asked(Channel::Metaso)) {
            let ch = Channel::Metaso;
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        if let Some(c) = self.glm.as_mut().filter(|_| asked(Channel::Glm)) {
            let ch = Channel::Glm;
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        if let Some(c) = self.kimi.as_mut().filter(|_| asked(Channel::Kimi)) {
            let ch = Channel::Kimi;
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        if let Some(c) = self.kagi.as_mut().filter(|_| asked(Channel::Kagi)) {
            let ch = Channel::Kagi;
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        if let Some(c) = self.gpt.as_mut().filter(|_| asked(Channel::Gpt)) {
            let ch = Channel::Gpt;
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        if let Some(c) = self.gemini.as_mut().filter(|_| asked(Channel::Gemini)) {
            let ch = Channel::Gemini;
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        if let Some(c) = self.doubao.as_mut().filter(|_| asked(Channel::Doubao)) {
            let ch = Channel::Doubao;
            tasks.push(Box::pin(async move { (ch, c.ask(q, images, &mut |d| on_delta(ch, d)).await) }));
        }
        for (ch, why) in self.failed.iter().filter(|(ch, _)| asked(*ch)) {
            let (ch, why) = (*ch, why.clone());
            tasks.push(Box::pin(async move { (ch, Err(anyhow::anyhow!(why))) }));
        }
        tasks
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_each_can_ask_one_channel() {
        let mut c = Clients { failed: vec![(Channel::Qq, "a".into()), (Channel::Kimi, "b".into())], ..Default::default() };
        let on_delta = |_: Channel, _: &str| {};
        assert_eq!(c.ask_each("q", &[], &on_delta, None).len(), 2);
        assert_eq!(c.ask_each("q", &[], &on_delta, Some(Channel::Kimi)).len(), 1);
        assert_eq!(c.ask_each("q", &[], &on_delta, Some(Channel::Glm)).len(), 0);
    }

    #[test]
    fn channels_without_image_support_refuse_images() {
        let mut c = Clients { failed: vec![(Channel::Kimi, "b".into())], ..Default::default() };
        let on_delta = |_: Channel, _: &str| {};
        let images = [Image { name: "a.png".into(), bytes: vec![1] }];
        let answers = collect(c.ask_each("q", &images, &on_delta, None));
        assert_eq!(answers.len(), 1);
        let (ch, r) = &answers[0];
        assert_eq!(*ch, Channel::Kimi);
        assert!(format!("{:#}", r.as_ref().unwrap_err()).contains("暂不支持图片"));
    }

    /// Runs the answers to completion.
    fn collect(tasks: FuturesUnordered<Pending<'_>>) -> Vec<(Channel, Result<Answer>)> {
        use futures_util::StreamExt;
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(tasks.collect())
    }

    #[test]
    fn image_format_comes_from_the_name() {
        let img = |n: &str| Image { name: n.into(), bytes: vec![] };
        assert_eq!(img("a.PNG").ext(), "png");
        assert_eq!(img("a.PNG").mime(), "image/png");
        assert_eq!(img("photo").ext(), "jpg");
        assert_eq!(img("x.jpeg").mime(), "image/jpeg");
    }
}
