//! Sending: list the files, offer them, then stream those the receiver lacks. Every file has a stream of its own, so one slow
//! file does not hold up others, and nothing larger than one chunk for each stream is held in memory.
use crate::engine::{Engine, open};
use crate::proto::{self, Have, Item, Kind, MAX_CHUNK, MAX_ITEMS, Msg, Offer};
use crate::route;
use crate::transfer::{State, Transfer};
use anyhow::{Context, Result, anyhow, bail, ensure};
use iroh::EndpointAddr;
use iroh::endpoint::Connection;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::sync::Notify;
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::timeout;

pub struct Job {
    pub t: Arc<Transfer>,
    pub offer: Offer,
    /// Where each item of the offer is
    pub sources: Vec<Origin>,
}

pub enum Origin {
    Path(PathBuf),
    /// Opened by somebody else, and possibly read by several transfers at once: never moved, only read at a place
    #[cfg(unix)]
    Open(String, Arc<File>),
}
impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path(p) => p.display().fmt(f),
            #[cfg(unix)]
            Self::Open(name, _) => name.fmt(f),
        }
    }
}
enum Input {
    Own(File),
    #[cfg(unix)]
    Shared(Arc<File>, u64),
}
impl Read for Input {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Own(f) => f.read(buf),
            #[cfg(unix)]
            Self::Shared(f, at) => {
                let n = std::os::unix::fs::FileExt::read_at(&**f, buf, *at)?;
                *at += n as u64;
                Ok(n)
            }
        }
    }
}
impl Input {
    fn go_to(&mut self, to: u64) -> std::io::Result<()> {
        match self {
            Self::Own(f) => f.seek(SeekFrom::Start(to)).map(|_| ()),
            #[cfg(unix)]
            Self::Shared(_, at) => {
                *at = to;
                Ok(())
            }
        }
    }
}

pub enum End {
    /// Worth another try
    Lost(anyhow::Error),
    Over(State, Option<String>),
}
impl<E: Into<anyhow::Error>> From<E> for End {
    fn from(e: E) -> Self {
        Self::Lost(e.into())
    }
}

/// Files and folders as they are now. Links are left out: they could point anywhere, and in circles.
pub fn scan(paths: &[PathBuf]) -> Result<(Vec<Item>, Vec<Origin>)> {
    let (mut items, mut sources) = (vec![], vec![]);
    for p in paths {
        let p = std::path::absolute(p)?;
        let full = p.canonicalize().with_context(|| format!("cannot open {}", p.display()))?;
        let name = p.file_name().or(full.file_name()).context("a whole disk cannot be sent")?;
        walk(&full, vec![name.to_string_lossy().into_owned()], &mut items, &mut sources)?;
    }
    ensure!(!items.is_empty(), "nothing to send");
    Ok((items, sources))
}
#[cfg(unix)]
pub fn scan_open(files: Vec<(Vec<String>, Option<Arc<File>>)>) -> Result<(Vec<Item>, Vec<Origin>)> {
    ensure!(!files.is_empty(), "nothing to send");
    let (mut items, mut sources) = (vec![], vec![]);
    for (path, file) in files {
        let name = path.join("/");
        match file {
            None => {
                items.push(Item { path, kind: Kind::Dir, size: 0, modified: None });
                sources.push(Origin::Path(name.into()));
            }
            Some(f) => {
                let m = f.metadata().with_context(|| format!("cannot open {name}"))?;
                ensure!(m.is_file(), "{name} is not an ordinary file");
                items.push(Item { path, kind: Kind::File, size: m.len(), modified: millis(&m) });
                sources.push(Origin::Open(name, f));
            }
        }
    }
    Ok((items, sources))
}
fn walk(p: &Path, path: Vec<String>, items: &mut Vec<Item>, sources: &mut Vec<Origin>) -> Result<()> {
    ensure!(items.len() < MAX_ITEMS, "more than {MAX_ITEMS} files; pack them into an archive first");
    ensure!(path.len() <= 64, "folders are nested too deeply at {}", p.display());
    let m = p.metadata().with_context(|| format!("cannot open {}", p.display()))?;
    if !m.is_file() && !m.is_dir() {
        return Ok(()); // sockets, devices
    }
    let kind = if m.is_dir() { Kind::Dir } else { Kind::File };
    items.push(Item { path: path.clone(), kind, size: if m.is_file() { m.len() } else { 0 }, modified: millis(&m) });
    sources.push(Origin::Path(p.into()));
    if m.is_dir() {
        let mut inside = std::fs::read_dir(p).with_context(|| format!("cannot open {}", p.display()))?.collect::<Result<Vec<_>, _>>()?;
        inside.sort_by_key(|e| e.file_name());
        for e in inside {
            if e.file_type()?.is_symlink() {
                continue;
            }
            let mut q = path.clone();
            q.push(e.file_name().to_string_lossy().into_owned());
            walk(&e.path(), q, items, sources)?;
        }
    }
    Ok(())
}
fn millis(m: &std::fs::Metadata) -> Option<i64> {
    let t = m.modified().ok()?;
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).ok(),
        Err(e) => i64::try_from(e.duration().as_millis()).ok().map(|v| -v),
    }
}

/// Keeps going until it is done, refused, or the connection stays away for too long
pub async fn run(e: Engine, job: Arc<Job>) {
    let t = &job.t;
    let _slot = tokio::select! {
        s = e.inner.queue.enter(&t.id) => s,
        _ = t.cancel.cancelled() => return e.over(t, State::Cancelled, None),
        _ = e.stopping() => return,
    };
    let mut lost = Instant::now();
    let mut wait = Duration::from_millis(500);
    let mut best = 0;
    loop {
        let r = attempt(&e, &job).await;
        let err = match r {
            Ok(()) => return e.over(t, State::Done, None),
            Err(End::Over(s, why)) => return e.over(t, s, why),
            Err(End::Lost(err)) => err,
        };
        let done = t.bytes_done.load(Relaxed);
        if done > best {
            (best, lost, wait) = (done, Instant::now(), Duration::from_millis(500)); // it got further, so patience starts again
        }
        tracing::info!("transfer {}: {err:#}", t.id);
        if lost.elapsed().as_secs() >= e.config().retry_for {
            return e.over(t, State::Failed, Some(format!("no connection: {err:#}. Send the same files again to go on where it stopped")));
        }
        t.set(State::Reconnecting, Some(format!("{err:#}")));
        tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = t.cancel.cancelled() => return e.over(t, State::Cancelled, None), _ = e.stopping() => return }
        wait = (wait * 2).min(Duration::from_secs(10));
    }
}

struct Todo {
    list: Mutex<VecDeque<u32>>,
    bell: Notify,
}
impl Todo {
    async fn next(&self) -> u32 {
        loop {
            let bell = self.bell.notified();
            if let Some(i) = self.list.lock().unwrap_or_else(|e| e.into_inner()).pop_front() {
                return i;
            }
            bell.await;
        }
    }
    fn add(&self, i: u32) {
        self.list.lock().unwrap_or_else(|e| e.into_inner()).push_back(i);
        self.bell.notify_one();
    }
}

async fn attempt(e: &Engine, job: &Arc<Job>) -> Result<(), End> {
    let t = &job.t;
    let first = !matches!(t.state(), State::Reconnecting);
    if first {
        t.set(State::Connecting, None);
    }
    let stopped = || End::Over(State::Cancelled, None);
    let (conn, mut s, mut r, _) = tokio::select! { c = open(e, EndpointAddr::new(t.peer)) => c?, _ = t.cancel.cancelled() => return Err(stopped()) };
    let _close = CloseLater(conn.clone());
    t.set_route(route::of(&conn));
    proto::send(&mut s, &Msg::Offer(job.offer.clone())).await?;
    if first {
        t.set(State::Waiting, None);
    }
    let (tx, mut control) = tokio::sync::mpsc::channel(64);
    let _reader = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        loop {
            let m = proto::recv(&mut r, true).await;
            let end = m.is_err();
            if tx.send(m).await.is_err() || end {
                return;
            }
        }
    }));
    let mut pause = t.local_pause.subscribe();
    let (have, done) = tokio::select! {
        m = control.recv() => match m.context("connection lost")?? {
            Msg::Accept { have, done } => (have, done),
            Msg::Decline { reason } => return Err(End::Over(State::Declined, Some(reason))),
            Msg::Cancel => return Err(End::Over(State::Cancelled, Some("cancelled by the other device".into()))),
            Msg::Fail { reason } => return Err(End::Over(State::Failed, Some(reason))),
            _ => return Err(anyhow!("unexpected answer").into()),
        },
        _ = t.cancel.cancelled() => { say_goodbye(&mut s, &conn).await; return Err(stopped()) }
    };
    let done: HashSet<u32> = done.into_iter().collect();
    let files: Vec<u32> = (0..job.offer.items.len() as u32).filter(|i| job.offer.items[*i as usize].kind == Kind::File).collect();
    let there = files.iter().filter(|i| done.contains(i));
    t.restart_at(there.clone().map(|i| job.offer.items[*i as usize].size).sum(), there.count());
    let have: Arc<HashMap<u32, Have>> = Arc::new(have.into_iter().map(|h| (h.index, h)).collect());
    let todo = Arc::new(Todo { list: Mutex::new(files.into_iter().filter(|i| !done.contains(i)).collect()), bell: Notify::new() });
    let again: Arc<Mutex<HashMap<u32, u32>>> = Arc::default();
    let sent: Arc<Mutex<HashSet<u32>>> = Arc::default(); // completely, as far as this side can tell
    t.run();
    e.emit(crate::engine::Event::Transfer(t.view()));
    if t.paused_here() {
        proto::send(&mut s, &Msg::Pause).await?;
    }

    let mut work = JoinSet::new();
    for _ in 0..e.config().streams.clamp(1, 16) {
        let (e, job, conn, todo, have, again, sent) = (e.clone(), job.clone(), conn.clone(), todo.clone(), have.clone(), again.clone(), sent.clone());
        work.spawn(async move {
            loop {
                let i = todo.next().await;
                let fresh = again.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&i);
                if send_file(&e, &job, &conn, i, if fresh { None } else { have.get(&i) }).await? {
                    sent.lock().unwrap_or_else(|e| e.into_inner()).insert(i);
                }
            }
            #[allow(unreachable_code)]
            Ok::<(), End>(())
        });
    }
    let mut beat = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            m = control.recv() => match m.context("connection lost")?? {
                Msg::FileDone { .. } => { t.files_done.fetch_add(1, Relaxed); }
                Msg::FileRetry { index } => {
                    let item = job.offer.items.get(index as usize).context("bad index")?;
                    let n = { let mut a = again.lock().unwrap_or_else(|e| e.into_inner()); let n = a.entry(index).or_default(); *n += 1; *n };
                    if n > 3 { return Err(End::Over(State::Failed, Some(format!("{} arrives damaged every time", item.path.join("/"))))) }
                    if sent.lock().unwrap_or_else(|e| e.into_inner()).remove(&index) { t.bytes_done.fetch_sub(item.size, Relaxed); }
                    todo.add(index);
                }
                Msg::Pause => t.pause_there(true),
                Msg::Resume => t.pause_there(false),
                Msg::Cancel => return Err(End::Over(State::Cancelled, Some("cancelled by the other device".into()))),
                Msg::Fail { reason } => return Err(End::Over(State::Failed, Some(reason))),
                Msg::Complete => { t.bytes_done.store(t.bytes, Relaxed); return Ok(()) }
                _ => return Err(anyhow!("unexpected message").into()),
            },
            Some(w) = work.join_next() => w.context("a worker stopped")??,
            r = pause.changed() => { r?; let on = *pause.borrow_and_update(); proto::send(&mut s, if on { &Msg::Pause } else { &Msg::Resume }).await?; }
            _ = t.cancel.cancelled() => { say_goodbye(&mut s, &conn).await; return Err(stopped()) }
            _ = beat.tick() => t.set_route(route::of(&conn)),
        }
    }
}

/// However an attempt ends, the connection does not stay behind
struct CloseLater(Connection);
impl Drop for CloseLater {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"done");
    }
}

/// So that the other side knows it was on purpose
pub async fn say_goodbye(s: &mut iroh::endpoint::SendStream, conn: &Connection) {
    let _ = timeout(Duration::from_secs(2), async {
        proto::send(s, &Msg::Cancel).await?;
        s.finish()?;
        conn.closed().await;
        anyhow::Ok(())
    })
    .await;
}

struct Source {
    file: Input,
    hash: blake3::Hasher,
    at: u64,
}

fn open_source(p: &Origin, item: &Item) -> Result<Input> {
    let (f, m) = match p {
        Origin::Path(path) => {
            let f = File::open(path).with_context(|| format!("cannot open {p}"))?;
            let m = f.metadata()?;
            (Input::Own(f), m)
        }
        #[cfg(unix)]
        Origin::Open(_, f) => (Input::Shared(f.clone(), 0), f.metadata()?),
    };
    if m.len() != item.size || millis(&m) != item.modified {
        bail!("{p} was changed after it was offered");
    }
    Ok(f)
}

/// Goes over the part the receiver says it has. Only what is the same on both sides is kept.
fn skip(mut f: Input, have: Option<&Have>, size: u64) -> Result<Source> {
    let (mut good, mut hash, mut at) = ((0, blake3::Hasher::new()), blake3::Hasher::new(), 0);
    let mut buf = vec![0; if have.is_some() { MAX_CHUNK } else { 0 }];
    'marks: for (to, want) in have.map_or(&[][..], |h| &h.marks) {
        if *to > size || *to <= at {
            break;
        }
        while at < *to {
            let n = f.read(&mut buf[..((*to - at).min(MAX_CHUNK as u64)) as usize])?;
            if n == 0 {
                break 'marks;
            }
            hash.update(&buf[..n]);
            at += n as u64;
        }
        if hash.finalize().as_bytes() != want {
            break;
        }
        good = (at, hash.clone());
    }
    f.go_to(good.0)?;
    Ok(Source { file: f, hash: good.1, at: good.0 })
}

/// False if the receiver did not want the rest of it
async fn send_file(e: &Engine, job: &Arc<Job>, conn: &Connection, index: u32, have: Option<&Have>) -> Result<bool, End> {
    let (t, i) = (&job.t, index as usize);
    let size = job.offer.items[i].size;
    let failed = |e: anyhow::Error| End::Over(State::Failed, Some(format!("{e:#}")));
    let (j, h) = (job.clone(), have.cloned());
    let mut src = spawn_blocking(move || skip(open_source(&j.sources[i], &j.offer.items[i])?, h.as_ref(), size)).await?.map_err(failed)?;
    t.bytes_done.fetch_add(src.at, Relaxed);
    t.resumed.fetch_add(src.at, Relaxed);
    t.set_current(&job.offer.items[i].path.join("/"));
    let mut out = conn.open_uni().await?;
    let mut head = index.to_be_bytes().to_vec();
    head.extend(src.at.to_be_bytes());
    let mut want = 256 << 10;
    // If the receiver stops only this stream, it says why on the control stream: nothing to do here
    macro_rules! put {
        ($b:expr) => {
            if let Err(err) = out.write_all($b).await {
                t.bytes_done.fetch_sub(src.at, Relaxed);
                return if conn.close_reason().is_none() { Ok(false) } else { Err(err.into()) };
            }
        };
    }
    put!(&head);
    while src.at < size {
        t.open().await;
        let n = ((size - src.at).min(e.inner.limiter.chunk(want) as u64)) as usize;
        e.inner.limiter.take(n).await;
        let (s, frame) = spawn_blocking(move || {
            let mut frame = vec![0; 36 + n];
            src.file.read_exact(&mut frame[36..])?;
            src.hash.update(&frame[36..]);
            src.at += n as u64;
            frame[..4].copy_from_slice(&(n as u32).to_be_bytes());
            frame[4..36].copy_from_slice(src.hash.finalize().as_bytes());
            std::io::Result::Ok((src, frame))
        })
        .await?
        .map_err(|e| failed(anyhow!("{}: {e}", job.sources[i])))?;
        src = s;
        let began = Instant::now();
        t.bytes_done.fetch_add(n as u64, Relaxed);
        put!(&frame);
        // Large chunks cost less, small ones react faster to a pause: follow the speed of the connection
        let took = began.elapsed();
        want = if took < Duration::from_millis(20) {
            (want * 2).min(MAX_CHUNK)
        } else if took > Duration::from_millis(200) {
            (want / 2).max(32 << 10)
        } else {
            want
        };
    }
    let mut tail = [0; 36];
    tail[4..].copy_from_slice(src.hash.finalize().as_bytes());
    put!(&tail);
    let _ = out.finish();
    Ok(true)
}
