use aether_share_core::route::{Route, Scope};
use aether_share_core::*;
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use std::collections::HashSet;
use std::io::{IsTerminal, Write};
use std::net::IpAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::broadcast::{Receiver, error::RecvError};

/// Send files straight to nearby devices: encrypted, verified, and going on where they stopped
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Where key, settings and trusted devices are kept
    #[arg(long, global = true, env = "AETHER_SHARE_DATA")]
    data: Option<PathBuf>,
    #[command(subcommand)]
    what: What,
}

#[derive(Subcommand)]
enum What {
    /// Wait for files
    Receive {
        /// Into this folder instead of the usual one
        #[arg(long)]
        folder: Option<PathBuf>,
        /// Take everything from everybody without asking. Only for networks you trust completely
        #[arg(long)]
        accept_all: bool,
        /// End after the first transfer
        #[arg(long)]
        once: bool,
    },
    /// Send files and folders. DEVICE is a name, the start of an id, an IP address or an invitation code
    Send {
        device: String,
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Send text or a link
    Text { device: String, text: String },
    /// Devices nearby, and trusted ones
    Devices {
        /// Seconds to look
        #[arg(long, default_value_t = 3)]
        wait: u64,
        #[arg(long)]
        json: bool,
    },
    /// Trust a device after comparing a code; without DEVICE, show an invitation for it to scan or paste
    Pair { device: Option<String> },
    /// See or change trust
    Trust {
        device: Option<String>,
        /// Take files from it without asking
        #[arg(long)]
        auto_accept: Option<bool>,
        #[arg(long)]
        block: Option<bool>,
        #[arg(long)]
        favorite: Option<bool>,
        /// Take trust back
        #[arg(long)]
        forget: bool,
    },
    /// Which way a connection takes, and how quick it is
    Check { device: String },
    /// Earlier transfers
    History {
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show the settings, or change one: name, downloads, conflict, internet, discovery, port, streams, parallel, limit, retry_for
    Config { key: Option<String>, value: Option<String> },
}

#[tokio::main]
async fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_env("AETHER_SHARE_LOG").unwrap_or_else(|_| "error".into());
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    match run(Args::parse()).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// False if it ran but did not succeed
async fn run(a: Args) -> Result<bool> {
    let dir = a.data.unwrap_or_else(store::default_dir);
    let e = Engine::start(&dir, None).await?;
    let r = tokio::select! {
        r = act(&e, a.what) => r,
        _ = tokio::signal::ctrl_c() => {
            eprintln!("\nStopped. What has arrived is kept: send the same files again to go on.");
            Ok(false)
        }
    };
    e.shutdown().await;
    r
}

async fn act(e: &Engine, what: What) -> Result<bool> {
    match what {
        What::Receive { folder, accept_all, once } => receive(e, folder.map(std::path::absolute).transpose()?, accept_all, once).await,
        What::Send { device, paths } => {
            let to = find(e, &device).await?;
            let ev = e.subscribe();
            let id = e.send_files(to, paths).await?;
            follow(ev, &id).await
        }
        What::Text { device, text } => {
            let to = find(e, &device).await?;
            let ev = e.subscribe();
            let id = e.send_text(to, text)?;
            follow(ev, &id).await
        }
        What::Devices { wait, json } => {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let l = e.devices();
            if json {
                println!("{}", serde_json::to_string_pretty(&l)?);
            } else if l.is_empty() {
                println!("Nobody found. Is Aether Share open on the other device, in the same network? A firewall has to let UDP 45710, 45711 and 5353 in.");
            }
            for d in l.iter().filter(|_| !json) {
                let at = d.addrs.first().map_or_else(|| "away".into(), |a| a.ip().to_string());
                println!("{:<24} {:<9} {:<16} {}{}", d.name, d.platform, at, d.id.fmt_short(), if d.trusted { "  trusted" } else { "" });
            }
            Ok(true)
        }
        What::Pair { device: Some(d) } if !is_code(&d) => {
            let id = find(e, &d).await?;
            let mut ev = e.subscribe();
            let (e2, start) = (
                e.clone(),
                tokio::spawn({
                    let e = e.clone();
                    async move { e.pair(id).await }
                }),
            );
            let ok = pairing(&e2, &mut ev).await;
            start.await??;
            ok
        }
        What::Pair { device: Some(code) } => {
            let t = Ticket::decode(&code)?;
            ensure!(t.token.is_some(), "this code only shows where the device is; it cannot pair");
            e.join(&t).await?;
            println!("{} is trusted now.", t.name);
            Ok(true)
        }
        What::Pair { device: None } => {
            if !e.reachable().await {
                eprintln!("No relay answers, so this code works in the same network only.");
            }
            let code = e.invite(true).encode()?;
            println!("{}\nScan this with the other device, or paste it there. It works once, for five minutes.\n\n{code}\n", qr(&code)?);
            let mut ev = e.subscribe();
            match tokio::time::timeout(Duration::from_secs(300), pairing(e, &mut ev)).await {
                Ok(r) => r,
                Err(_) => bail!("nobody used the code"),
            }
        }
        What::Trust { device, auto_accept, block, favorite, forget } => {
            let Some(d) = device else {
                for p in e.peers() {
                    let marks = [(p.trusted, "trusted"), (p.auto_accept, "accepts automatically"), (p.favorite, "favourite"), (p.blocked, "blocked")];
                    println!("{:<24} {:<9} {}  {}", p.name, p.platform, p.id.fmt_short(), marks.iter().filter(|m| m.0).map(|m| m.1).collect::<Vec<_>>().join(", "));
                }
                return Ok(true);
            };
            let id = find(e, &d).await?;
            if forget {
                e.forget(id);
                println!("Forgotten.");
                return Ok(true);
            }
            let trusted = e.peers().iter().any(|p| p.id == id && p.trusted);
            ensure!(auto_accept != Some(true) || trusted, "pair with this device first");
            e.update_peer(id, |p| {
                p.auto_accept = auto_accept.unwrap_or(p.auto_accept);
                p.blocked = block.unwrap_or(p.blocked);
                p.favorite = favorite.unwrap_or(p.favorite);
            });
            println!("Saved.");
            Ok(true)
        }
        What::Check { device } => {
            let id = find(e, &device).await?;
            let t = Instant::now();
            let r = e.check(id).await?;
            println!("{}, {:.1} ms there and back, connected in {:.0} ms", way(&r), r.rtt_ms, t.elapsed().as_secs_f64() * 1000.0);
            Ok(true)
        }
        What::History { clear, json } => {
            if clear {
                e.clear_history()?;
            } else if json {
                println!("{}", serde_json::to_string_pretty(&e.history())?);
            } else {
                for h in e.history() {
                    println!("{} {} {:<24} {:<32} {:>10}  {}", if h.incoming { "from" } else { "to  " }, h.state, h.peer_name, h.title, size(h.bytes as f64), h.error.unwrap_or_default());
                }
            }
            Ok(true)
        }
        What::Config { key, value } => {
            let c = serde_json::to_value(e.config())?;
            let Some(k) = key else {
                println!("{}", serde_json::to_string_pretty(&c)?);
                return Ok(true);
            };
            let old = c.get(&k).with_context(|| format!("there is no setting {k}"))?;
            let Some(v) = value else {
                println!("{old}");
                return Ok(true);
            };
            let mut new = c.clone();
            new[&k] = if old.is_string() { v.clone().into() } else { serde_json::from_str(&v).unwrap_or(v.clone().into()) };
            e.set_config(serde_json::from_value(new).with_context(|| format!("{v} does not fit {k}"))?).await?;
            println!("Saved.");
            Ok(true)
        }
    }
}

fn is_code(s: &str) -> bool {
    s.trim().to_ascii_uppercase().starts_with("AETHERSHARE:")
}

async fn find(e: &Engine, s: &str) -> Result<EndpointId> {
    if is_code(s) {
        return e.join(&Ticket::decode(s)?).await;
    }
    if let Ok(ip) = s.parse::<IpAddr>() {
        return Ok(e.ask_address(ip).await?.id);
    }
    let t = Instant::now();
    loop {
        let l = e.devices();
        // A blocked device is not listed, but can be named to unblock it
        let peers = e.peers();
        let all: HashSet<EndpointId> = l
            .iter()
            .map(|d| (d.id, &d.name))
            .chain(peers.iter().map(|p| (p.id, &p.name)))
            .filter(|(id, n)| n.eq_ignore_ascii_case(s) || (s.len() >= 6 && id.to_string().starts_with(s)))
            .map(|x| x.0)
            .collect();
        match all.len() {
            // Two may claim the same name; only the id cannot be copied
            2.. => bail!("several devices are called {s}; use the id that `aether-share devices` shows"),
            1 if t.elapsed() > Duration::from_millis(1500) || l.iter().any(|d| d.online && d.trusted && all.contains(&d.id)) => return all.into_iter().next().context("nobody"),
            _ if t.elapsed() > Duration::from_secs(6) => bail!("{s} was not found; `aether-share devices` shows who is there"),
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn next(r: &mut Receiver<Event>) -> Result<Event> {
    loop {
        match r.recv().await {
            Ok(e) => return Ok(e),
            Err(RecvError::Lagged(_)) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

async fn ask(q: &str) -> Result<bool> {
    ensure!(std::io::stdin().is_terminal(), "somebody has to answer, but there is no terminal");
    print!("{q} [y/N] ");
    std::io::stdout().flush()?;
    let mut l = String::new();
    BufReader::new(tokio::io::stdin()).read_line(&mut l).await?;
    Ok(matches!(l.trim().to_lowercase().as_str(), "y" | "yes"))
}

async fn pairing(e: &Engine, ev: &mut Receiver<Event>) -> Result<bool> {
    loop {
        match next(ev).await? {
            Event::PairCode { peer, name, code } => compare(e, peer, &name, &code).await?,
            Event::Paired { name, ok, .. } => {
                println!("{}", if ok { format!("{name} is trusted now.") } else { "Not paired.".into() });
                return Ok(ok);
            }
            _ => {}
        }
    }
}
async fn compare(e: &Engine, peer: EndpointId, name: &str, code: &str) -> Result<()> {
    let r = ask(&format!("{name} shows a code. Is it {} {}?", &code[..3], &code[3..])).await;
    e.answer_pair(peer, *r.as_ref().unwrap_or(&false));
    r.map(|_| ())
}

async fn receive(e: &Engine, folder: Option<PathBuf>, all: bool, once: bool) -> Result<bool> {
    let mut ev = e.subscribe();
    let to = folder.clone().unwrap_or_else(|| e.config().downloads);
    println!("{} is ready. Files go to {}", e.config().name, to.display());
    let mut line = Line::default();
    loop {
        match next(&mut ev).await? {
            Event::Offer(v) => {
                line.end();
                let known = e.peers().iter().any(|p| p.id == v.peer && p.trusted);
                let q = format!("{} {}wants to send {} ({} files, {}). Accept?", v.peer_name, if known { "" } else { "(not paired) " }, v.title, v.files, size(v.bytes as f64));
                let ok = all
                    || ask(&q).await.unwrap_or_else(|e| {
                        eprintln!("Declined {}: {e}", v.title);
                        false
                    });
                let _ = e.answer(&v.id, if ok { Answer::Accept { folder: folder.clone() } } else { Answer::Decline });
            }
            Event::Text { name, text, .. } => {
                line.end();
                // Control characters could operate the terminal
                println!("{name}: {}", text.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').collect::<String>());
            }
            Event::PairCode { peer, name, code } => {
                line.end();
                let _ = compare(e, peer, &name, &code).await;
            }
            Event::Paired { name, ok, .. } => println!("{name}: {}", if ok { "paired" } else { "not paired" }),
            Event::Transfer(v) if v.incoming => {
                line.show(&v);
                if v.state.over() && once {
                    return Ok(v.state == State::Done);
                }
            }
            _ => {}
        }
    }
}

async fn follow(mut ev: Receiver<Event>, id: &str) -> Result<bool> {
    let mut line = Line::default();
    loop {
        if let Event::Transfer(v) = next(&mut ev).await?
            && v.id == id
        {
            line.show(&v);
            if v.state.over() {
                return Ok(v.state == State::Done);
            }
        }
    }
}

/// One line that is written over in a terminal; elsewhere only changes of state are written
#[derive(Default)]
struct Line {
    open: bool,
    last: Option<(String, State)>,
    began: Option<Instant>,
}
impl Line {
    fn end(&mut self) {
        if std::mem::take(&mut self.open) {
            println!();
        }
    }
    fn show(&mut self, v: &View) {
        let term = std::io::stdout().is_terminal();
        if v.state == State::Running && (self.began.is_none() || self.last.as_ref().is_none_or(|l| l.0 != v.id || l.1 == State::Waiting)) {
            self.began = Some(Instant::now());
        }
        let now = Some((v.id.clone(), v.state));
        if !term && self.last == now {
            return;
        }
        self.last = now;
        let share = if v.bytes == 0 { 100.0 } else { v.bytes_done as f64 * 100.0 / v.bytes as f64 };
        let state = format!("{:?}", v.state).to_lowercase();
        let mut s = format!("{}: {state}", v.title);
        match v.state {
            State::Running | State::Paused => {
                s += &format!("  {share:.0}% of {}  {}/s{}  {}", size(v.bytes as f64), size(v.speed), v.seconds_left.map_or(String::new(), |t| format!("  {t:.0} s left")), way(&v.route))
            }
            State::Done => {
                s += &format!(
                    "  {} files, {}{}, every byte verified{}",
                    v.files,
                    size(v.bytes as f64),
                    self.began.take().map_or(String::new(), |t| format!(" in {:.2} s", t.elapsed().as_secs_f64())),
                    if v.resumed > 0 { format!(", {} of it from before", size(v.resumed as f64)) } else { String::new() }
                )
            }
            State::Waiting => s += &format!("  {} has to agree", if v.incoming { "you" } else { &v.peer_name }),
            _ => s += &v.error.as_ref().map_or(String::new(), |e| format!("  {e}")),
        }
        if term {
            print!("\r\x1b[2K{s}");
            let _ = std::io::stdout().flush();
            self.open = true;
            if v.state.over() {
                self.end();
            }
        } else {
            println!("{s}");
        }
    }
}

fn way(r: &Route) -> String {
    match r.scope {
        Scope::Local => format!("local, {}", r.medium),
        Scope::Internet => "directly over the internet".into(),
        Scope::Relay => format!("through the relay {}", r.address),
        Scope::Unknown => "connecting".into(),
    }
}

fn size(b: f64) -> String {
    let (mut b, mut u) = (b, 0);
    while b >= 1000.0 && u < 4 {
        b /= 1000.0;
        u += 1;
    }
    format!("{b:.*} {}", usize::from(u > 0), ["B", "kB", "MB", "GB", "TB"][u])
}

fn qr(s: &str) -> Result<String> {
    let c = qrcode::QrCode::new(s.as_bytes())?;
    Ok(c.render::<qrcode::render::unicode::Dense1x2>().dark_color(qrcode::render::unicode::Dense1x2::Light).light_color(qrcode::render::unicode::Dense1x2::Dark).build())
}
