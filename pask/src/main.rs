mod chatglm;
mod chatgpt;
mod config;
mod doubao;
mod gemini;
mod kagi;
mod kimi;
mod login;
mod markdown;
mod metaso;
mod output;
mod syntax;
mod tui;
mod yuanbao;

use std::cell::RefCell;
use std::future::Future;
use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::pin::Pin;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use futures_util::{StreamExt, stream::FuturesUnordered};
use rustyline::{DefaultEditor, error::ReadlineError};

use chatglm::Chatglm;
use chatgpt::Chatgpt;
use doubao::Doubao;
use gemini::Gemini;
use kagi::Kagi;
use kimi::Kimi;
use metaso::Metaso;
use output::{Format, Output};
use yuanbao::Yuanbao;

pub const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36";

/// One channel's answer to one question.
#[derive(Default)]
pub struct Answer {
    /// Markdown text.
    pub text: String,
    /// Suggested follow-up questions.
    pub related: Vec<String>,
    /// Numbered source list, if the channel gives one.
    pub sources: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, serde::Deserialize)]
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
}

/// Ask several web AI search engines at once, in a multi-turn chat.
#[derive(Parser)]
#[command(name = "pask", version)]
struct Cli {
    /// First question, the same as `-q`; several words are joined with spaces. A single
    /// `login` or `logout` is the subcommand, so ask that with `-q`.
    #[arg(value_name = "QUESTION", conflicts_with = "question")]
    words: Vec<String>,
    /// First question. Without it, pask reads the question from stdin when stdin is not a
    /// terminal, and otherwise starts at an empty prompt. With it, the line mode reads
    /// follow-up questions from stdin, one per line.
    #[arg(short, long, value_name = "TEXT")]
    question: Option<String>,
    /// Channels to ask. Default: `channels` in the config file, or else qq and metaso.
    #[arg(short, long, value_enum, value_delimiter = ',')]
    channel: Vec<Channel>,
    /// Also show the source list under each answer (not in JSON output, which always has it).
    #[arg(short, long)]
    sources: bool,
    /// How to print answers. Default: stream in the TUI, text in the line mode. JSON
    /// formats write one event per line to stdout and always use the line mode.
    #[arg(short, long, value_enum)]
    output: Option<Format>,
    /// Use the line mode even in a terminal. Without it, pask opens the TUI (one column
    /// per channel, input box below) whenever stdout is a terminal.
    #[arg(long)]
    no_tui: bool,
    /// Continue conversations from an earlier run: the `session` object of its last
    /// JSON `done` event. Channels without a saved state start a new conversation.
    #[arg(long, value_name = "JSON")]
    resume: Option<String>,
    /// Config file. Default: $PASK_CONFIG, or ~/.config/pask/config.toml.
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Log in to a channel's site in a browser window and save the session for pask.
    Login {
        #[arg(value_enum)]
        channel: Channel,
        /// Browser to open: chrome, edge, chromium, ego (ego lite), or a path. Default: `[browser] path`,
        /// else the system default browser when it is one of those, else the first installed.
        #[arg(long, value_name = "NAME|PATH")]
        browser: Option<String>,
    },
    /// Forget the session `pask login` saved for a channel.
    Logout {
        #[arg(value_enum)]
        channel: Channel,
    },
}

const HELP: &str = "commands: /new  start a new conversation   /exit  quit (or Ctrl-D)";

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Some(Command::Login { channel, browser }) => {
            let (cfg, _) = config::load(cli.config.as_deref())?;
            return login::login(*channel, browser.as_deref(), cfg.browser.path.as_deref()).await;
        }
        Some(Command::Logout { channel }) => return login::logout(*channel),
        None => {}
    }
    let stdin_tty = std::io::stdin().is_terminal();
    let tui = use_tui(cli.no_tui, cli.output, std::io::stdout().is_terminal(), stdin_tty || keyboard_available());
    let question = cli.question.clone().or_else(|| (!cli.words.is_empty()).then(|| cli.words.join(" ")));
    let first = match question {
        Some(q) => Some(q),
        None if !stdin_tty => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).context("read the question from stdin")?;
            Some(s)
        }
        None => None,
    };
    let first = first.map(|q| q.trim().to_string()).filter(|q| !q.is_empty());
    let resume: serde_json::Value = match &cli.resume {
        Some(s) => serde_json::from_str(s).context("--resume is not valid JSON")?,
        None => serde_json::Value::Null,
    };
    let (cfg, cfg_path) = config::load(cli.config.as_deref())?;
    let theme = tui::Theme::from_config(&cfg.theme, std::env::var("NO_COLOR").ok().as_deref())?;
    let kagi_login = config::load_session(Channel::Kagi)?.and_then(|s| s.cookie_value("kagi_session"));
    let kagi_session = config::kagi_session(
        std::env::var("PASK_KAGI_SESSION").ok(),
        kagi_login,
        &cfg,
        config::legacy_kagi_session()?,
    );
    let channels = if !cli.channel.is_empty() {
        cli.channel.clone()
    } else if !cfg.channels.is_empty() {
        cfg.channels.clone()
    } else {
        vec![Channel::Qq, Channel::Metaso]
    };

    let mut clients = Clients::default();
    for &ch in &channels {
        let saved = resume[ch.id()].is_object().then_some(&resume[ch.id()]);
        let r = connect(&mut clients, ch, saved, &cfg, cfg_path.as_deref(), kagi_session.as_deref()).await;
        if let Err(e) = r {
            // The channel still gets a column; each question shows why it cannot answer.
            clients.failed.push((ch, format!("{e:#}")));
        }
    }
    if tui {
        let live = cli.output != Some(Format::Text);
        return tui::run(clients, first, live, cli.sources, theme).await;
    }
    let names: Vec<&str> = clients.channels().iter().map(|c| c.label()).collect();
    eprintln!("pask: asking {}. {HELP}", names.join(" + "));

    let out = RefCell::new(Output::new(Box::new(std::io::stdout()), cli.output.unwrap_or(Format::Text), cli.sources));
    let mut rl = DefaultEditor::new()?;
    let mut pending = first;
    loop {
        let line = match pending.take() {
            Some(q) => q,
            None => match rl.readline("› ") {
                Ok(l) => l,
                Err(ReadlineError::Interrupted) => continue,
                Err(ReadlineError::Eof) => break,
                Err(e) => return Err(e.into()),
            },
        };
        let q = line.trim();
        if q.is_empty() {
            continue;
        }
        let _ = rl.add_history_entry(q);
        match q {
            "/exit" | "/quit" => break,
            "/new" => {
                clients.reset();
                eprintln!("(new conversation)");
                continue;
            }
            "/help" => {
                eprintln!("{HELP}");
                continue;
            }
            _ => {}
        }
        ask_all(&mut clients, q, &out).await;
        out.borrow_mut().end(clients.state());
    }
    Ok(())
}

type Pending<'a> = Pin<Box<dyn Future<Output = (Channel, Result<Answer>)> + 'a>>;

/// Connects one channel into `clients`.
async fn connect(
    clients: &mut Clients,
    ch: Channel,
    saved: Option<&serde_json::Value>,
    cfg: &config::Config,
    cfg_path: Option<&std::path::Path>,
    kagi_session: Option<&str>,
) -> Result<()> {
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

impl Clients {
    /// The channels asked, connected or not, in display order.
    pub fn channels(&self) -> Vec<Channel> {
        Channel::value_variants()
            .iter()
            .copied()
            .filter(|&ch| {
                let up = match ch {
                    Channel::Qq => self.qq.is_some(),
                    Channel::Metaso => self.metaso.is_some(),
                    Channel::Glm => self.glm.is_some(),
                    Channel::Kimi => self.kimi.is_some(),
                    Channel::Kagi => self.kagi.is_some(),
                    Channel::Gpt => self.gpt.is_some(),
                    Channel::Gemini => self.gemini.is_some(),
                    Channel::Doubao => self.doubao.is_some(),
                };
                up || self.failed.iter().any(|(c, _)| *c == ch)
            })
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
    fn state(&self) -> serde_json::Value {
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

    /// Starts asking `q` on every channel, or only on `only`. Each future yields one
    /// channel's answer; text goes to `on_delta` as it arrives.
    pub fn ask_each<'a>(
        &'a mut self,
        q: &'a str,
        on_delta: &'a dyn Fn(Channel, &str),
        only: Option<Channel>,
    ) -> FuturesUnordered<Pending<'a>> {
        let tasks: FuturesUnordered<Pending> = FuturesUnordered::new();
        let asked = |ch: Channel| only.is_none_or(|o| o == ch);
        if let Some(c) = self.qq.as_mut().filter(|_| asked(Channel::Qq)) {
            tasks.push(Box::pin(async move { (Channel::Qq, c.ask(q, &mut |d| on_delta(Channel::Qq, d)).await) }));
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
            tasks.push(Box::pin(async move { (ch, c.ask(q, &mut |d| on_delta(ch, d)).await) }));
        }
        for (ch, why) in self.failed.iter().filter(|(ch, _)| asked(*ch)) {
            let (ch, why) = (*ch, why.clone());
            tasks.push(Box::pin(async move { (ch, Err(anyhow::anyhow!(why))) }));
        }
        tasks
    }
}

/// Asks every channel at once. `out` gets each channel's text as it arrives and each
/// answer as soon as it is ready. The caller ends the turn with `Output::end`.
async fn ask_all(clients: &mut Clients, q: &str, out: &RefCell<Output>) {
    let on_delta = |ch, d: &str| out.borrow_mut().delta(ch, d);
    let channels = clients.channels();
    let mut tasks = clients.ask_each(q, &on_delta, None);
    out.borrow_mut().begin(q, &channels);
    let mut interrupted = false;
    loop {
        tokio::select! {
            next = tasks.next() => match next {
                Some((ch, r)) => out.borrow_mut().answer(ch, r),
                None => break,
            },
            _ = tokio::signal::ctrl_c() => {
                interrupted = true;
                break;
            }
        }
    }
    drop(tasks);
    out.borrow_mut().interrupted = interrupted;
}

/// The TUI needs stdout on a terminal, keys from a terminal (stdin, or `/dev/tty` when
/// stdin is a pipe), and an on-screen format.
fn use_tui(no_tui: bool, output: Option<Format>, stdout_tty: bool, keyboard: bool) -> bool {
    !no_tui && stdout_tty && keyboard && !matches!(output, Some(Format::Json | Format::StreamJson))
}

/// Whether keys can be read from the controlling terminal while stdin is a pipe.
fn keyboard_available() -> bool {
    std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_tui_only_on_a_terminal() {
        assert!(use_tui(false, None, true, true));
        assert!(use_tui(false, Some(Format::Stream), true, true));
        assert!(use_tui(false, Some(Format::Text), true, true));
        assert!(!use_tui(true, None, true, true));
        assert!(!use_tui(false, None, false, true), "stdout piped");
        assert!(!use_tui(false, None, true, false), "no terminal for keys");
        assert!(!use_tui(false, Some(Format::Json), true, true));
        assert!(!use_tui(false, Some(Format::StreamJson), true, true));
    }

    #[test]
    fn ask_each_can_ask_one_channel() {
        let mut c = Clients { failed: vec![(Channel::Qq, "a".into()), (Channel::Kimi, "b".into())], ..Default::default() };
        let on_delta = |_: Channel, _: &str| {};
        assert_eq!(c.ask_each("q", &on_delta, None).len(), 2);
        assert_eq!(c.ask_each("q", &on_delta, Some(Channel::Kimi)).len(), 1);
        assert_eq!(c.ask_each("q", &on_delta, Some(Channel::Glm)).len(), 0);
    }

    #[test]
    fn question_is_a_flag_or_the_positional_words() {
        let cli = Cli::try_parse_from(["pask", "-q", "1+1", "-c", "qq"]).unwrap();
        assert_eq!(cli.question.as_deref(), Some("1+1"));
        let cli = Cli::try_parse_from(["pask", "-c", "qq", "Rust 的所有权", "是什么"]).unwrap();
        assert_eq!(cli.words, ["Rust 的所有权", "是什么"]);
        assert!(cli.command.is_none());
        assert!(Cli::try_parse_from(["pask", "-q", "a", "b"]).is_err());
        let cli = Cli::try_parse_from(["pask", "login", "kimi"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Login { channel: Channel::Kimi, .. })));
        let cli = Cli::try_parse_from(["pask", "--config", "/tmp/x.toml", "logout", "glm"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Logout { channel: Channel::Glm })));
        assert!(Cli::try_parse_from(["pask", "login 是什么"]).unwrap().command.is_none());
    }
}
