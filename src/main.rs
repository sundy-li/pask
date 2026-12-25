use std::cell::RefCell;
use std::io::{IsTerminal, Read};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use rustyline::{DefaultEditor, error::ReadlineError};

use pask_cli::output::{Format, Output};
use pask_cli::{Channel, Clients, Image, config, connect_channel, login, tui};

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
    /// An image to send with the first question; repeat for several. Only 豆包 (doubao) takes
    /// images; other channels answer that question with an error.
    #[arg(long, value_name = "PATH")]
    image: Vec<PathBuf>,
    /// Config file. Default: $PASK_CONFIG, or ~/.config/pask/config.toml.
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Log in to a channel in a browser window and save its session.
    Login {
        #[arg(value_enum)]
        channel: Channel,
        /// Browser binary to use (Chrome, Edge, or Chromium). Default: auto-detect.
        #[arg(long, value_name = "PATH")]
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
    let mut images = Vec::new();
    for path in &cli.image {
        let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        let name = path.file_name().map_or_else(|| "image.jpg".into(), |n| n.to_string_lossy().into_owned());
        images.push(Image { name, bytes });
    }
    if !images.is_empty() && first.is_none() {
        anyhow::bail!("--image needs a question to go with it (-q)");
    }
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
        let r = connect_channel(&mut clients, ch, saved, &cfg, cfg_path.as_deref(), kagi_session.as_deref()).await;
        if let Err(e) = r {
            // The channel still gets a column; each question shows why it cannot answer.
            clients.failed.push((ch, format!("{e:#}")));
        }
    }
    if tui {
        let live = cli.output != Some(Format::Text);
        return tui::run(clients, first, images, live, cli.sources, theme).await;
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
        let images = std::mem::take(&mut images);
        ask_all(&mut clients, q, &images, &out).await;
        out.borrow_mut().end(clients.state());
    }
    Ok(())
}

/// Asks every channel at once. `out` gets each channel's text as it arrives and each
/// answer as soon as it is ready. The caller ends the turn with `Output::end`.
async fn ask_all(clients: &mut Clients, q: &str, images: &[Image], out: &RefCell<Output>) {
    let on_delta = |ch, d: &str| out.borrow_mut().delta(ch, d);
    let channels = clients.channels();
    let mut tasks = clients.ask_each(q, images, &on_delta, None);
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
