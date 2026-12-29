//! Receiving: ask the person, take the files into a hidden folder next to their destination, verify, and only then
//! move each one into place. What has arrived survives a lost connection and a restart.
use crate::engine::{Answer, Engine, Event, Key};
use crate::library::Arrived;
use crate::names;
use crate::proto::{self, Hash, Have, Hello, Kind, MAX_CHUNK, Msg, Offer};
use crate::route;
use crate::send::{End, say_goodbye};
use crate::store::{Conflict, now, read_json, write_json};
use crate::transfer::{New, State, Transfer};
use anyhow::{Context, Result, anyhow, ensure};
use iroh::EndpointId;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::timeout;

pub const PARTIAL: &str = ".aether-partial";
const PATIENCE: Duration = Duration::from_secs(120);
/// Points at which a partial file can go on if its end was damaged
const MARKS: u64 = 32;
const KEEP: u64 = 7 * 24 * 3600;

/// Written once the person has agreed, so that a transfer goes on without asking twice
#[derive(Serialize, Deserialize, Clone)]
struct Saved {
    peer: EndpointId,
    /// Over the whole offer: agreement holds for exactly these files
    offer: Hash,
    dest: PathBuf,
    /// Name of a sent folder -> name it got here
    roots: HashMap<String, String>,
    conflict: Conflict,
    /// The person chose this folder for this transfer: nothing is sorted away from it
    #[serde(default)]
    chosen: bool,
    at: u64,
}

struct Job {
    e: Engine,
    t: Arc<Transfer>,
    offer: Offer,
    names: Vec<Vec<String>>,
    saved: Saved,
    partial: PathBuf,
    /// State of the hash at each mark of the partial files
    marks: Mutex<HashMap<u32, Vec<(u64, blake3::Hasher)>>>,
    busy: Mutex<HashSet<u32>>,
    done: Mutex<HashSet<u32>>,
}

impl Job {
    fn target(&self, i: usize) -> PathBuf {
        let mut p = self.names[i].clone();
        if let (true, Some(r)) = (p.len() > 1 || self.offer.items[i].kind == Kind::Dir, self.saved.roots.get(&p[0])) {
            p[0].clone_from(r);
        }
        names::join(&self.saved.dest, &p)
    }
    fn part(&self, i: u32) -> PathBuf {
        self.partial.join(format!("{i}.part"))
    }
}

pub async fn run(e: &Engine, conn: Connection, mut s: SendStream, r: RecvStream, hello: Hello, offer: Offer) -> Result<()> {
    let peer = conn.remote_id();
    if let Err(err) = offer.check() {
        proto::send(&mut s, &Msg::Decline { reason: format!("{err:#}") }).await?;
        s.finish()?;
        let _ = timeout(Duration::from_secs(5), conn.closed()).await; // closing at once would lose the answer
        return Ok(());
    }
    // The same transfer on a new connection replaces the old one, which may not have noticed yet that it is dead
    let key: Key = (peer, offer.id.clone());
    let lane = e.lane(&key, &conn);
    let _alone = timeout(Duration::from_secs(15), lane.lock_owned()).await.context("the earlier connection does not end")?;
    let t = match e.transfer(&offer.id).filter(|t| t.incoming && t.peer == peer && !t.state().over()) {
        Some(t) => t,
        None => {
            let title = offer.text.as_ref().map_or_else(|| title(&offer), |_| "Text".into());
            let files = offer.items.iter().filter(|i| i.kind == Kind::File).count();
            let t = Arc::new(Transfer::new(New { id: offer.id.clone(), incoming: true, peer, peer_name: e.name_of(peer, &hello.name), title, files, bytes: offer.total(), text: None }));
            t.set(State::Waiting, None);
            e.add(t.clone());
            t
        }
    };
    t.set_route(route::of(&conn));
    let end = work(e, &conn, &mut s, r, &t, offer).await;
    let folder = folder(e, &key);
    match end {
        Ok(()) => {
            e.over(&t, State::Done, None);
            let _ = timeout(Duration::from_secs(5), conn.closed()).await;
        }
        Err(End::Over(state, why)) => {
            if state == State::Failed || state == State::Declined {
                let reason = why.clone().unwrap_or_else(|| "stopped".into());
                let m = if state == State::Failed { Msg::Fail { reason } } else { Msg::Decline { reason } };
                let _ = proto::send(&mut s, &m).await;
                let _ = s.finish();
                let _ = timeout(Duration::from_secs(2), conn.closed()).await;
            }
            if state == State::Cancelled {
                forget(&folder);
            }
            e.over(&t, state, why);
        }
        Err(End::Lost(err)) => {
            if t.state() == State::Waiting {
                e.over(&t, State::Cancelled, Some("the other device went away".into()));
            } else if t.set(State::Reconnecting, Some(format!("{err:#}"))) {
                let (e, t, after) = (e.clone(), t.clone(), e.config().retry_for + 30);
                let had = t.bytes_done.load(Relaxed);
                tokio::spawn(async move {
                    tokio::select! { _ = tokio::time::sleep(Duration::from_secs(after)) => {}, _ = t.cancel.cancelled() => { forget(&folder); return e.over(&t, State::Cancelled, None) }, _ = e.stopping() => return }
                    if t.state() == State::Reconnecting && t.bytes_done.load(Relaxed) == had {
                        e.over(&t, State::Failed, Some("the connection did not come back. What has arrived is kept for a week".into()));
                    }
                });
            }
        }
    }
    conn.close(0u32.into(), b"done");
    Ok(())
}

pub fn title(o: &Offer) -> String {
    let top: Vec<&String> = o.items.iter().filter(|i| i.path.len() == 1).map(|i| &i.path[0]).collect();
    match top.as_slice() {
        [] => "Files".into(),
        [one] => names::clean(one),
        [one, rest @ ..] => format!("{} and {} more", names::clean(one), rest.len()),
    }
}

fn folder(e: &Engine, key: &Key) -> PathBuf {
    e.inner.store.dir.join("incoming").join(format!("{}-{}", &key.0.to_string()[..16], key.1))
}
/// Removes what is left of an unfinished transfer
fn forget(folder: &Path) {
    if let Ok(Some(s)) = read_json::<Saved>(&folder.join("state.json")) {
        if let Some(name) = folder.file_name() {
            let _ = fs::remove_dir_all(s.dest.join(PARTIAL).join(name));
        }
        let _ = fs::remove_dir(s.dest.join(PARTIAL));
    }
    let _ = fs::remove_dir_all(folder);
}
/// Unfinished transfers are kept for a week
pub fn sweep(dir: &Path) {
    for d in fs::read_dir(dir.join("incoming")).into_iter().flatten().flatten() {
        let old = match read_json::<Saved>(&d.path().join("state.json")) {
            Ok(Some(s)) => now().saturating_sub(s.at) > KEEP,
            _ => true,
        };
        if old {
            forget(&d.path());
        }
    }
}

async fn work(e: &Engine, conn: &Connection, s: &mut SendStream, mut r: RecvStream, t: &Arc<Transfer>, offer: Offer) -> Result<(), End> {
    let (tx, mut control) = tokio::sync::mpsc::channel(64);
    let _reader = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        loop {
            let m = proto::recv(&mut r, false).await;
            let end = m.is_err();
            if tx.send(m).await.is_err() || end {
                return;
            }
        }
    }));
    let cancelled_there = || End::Over(State::Cancelled, Some("cancelled by the other device".into()));
    let folder = folder(e, &(t.peer, offer.id.clone()));
    let print = *blake3::hash(&serde_json::to_vec(&offer).map_err(anyhow::Error::from)?).as_bytes();
    let failed = |err: anyhow::Error| End::Over(State::Failed, Some(format!("{err:#}")));
    let saved = match read_json::<Saved>(&folder.join("state.json")).ok().flatten().filter(|s| s.offer == print && s.peer == t.peer) {
        Some(s) => s,
        None => {
            let (dest, chosen) = if e.auto_accepts(t.peer) {
                (e.config().downloads, false)
            } else {
                let Some(answer) = e.ask_offer(t) else { return Err(End::Over(State::Declined, Some("too many open questions".into()))) };
                tokio::select! {
                    a = timeout(PATIENCE, answer) => match a {
                        Ok(Ok(Answer::Accept { folder })) => folder.map_or_else(|| (e.config().downloads, false), |f| (f, true)),
                        Ok(Ok(Answer::Decline)) => return Err(End::Over(State::Declined, Some("declined".into()))),
                        _ => return Err(End::Over(State::Declined, Some("nobody answered".into()))),
                    },
                    m = control.recv() => return Err(match m { Some(Ok(Msg::Cancel)) => cancelled_there(), _ => anyhow!("connection lost").into() }),
                    _ = conn.closed() => return Err(anyhow!("connection lost").into()),
                    _ = t.cancel.cancelled() => { say_goodbye(s, conn).await; return Err(End::Over(State::Cancelled, None)) }
                }
            };
            Saved { peer: t.peer, offer: print, dest, roots: HashMap::new(), conflict: e.config().conflict, chosen, at: now() }
        }
    };
    if let Some(text) = &offer.text {
        e.emit(Event::Text { peer: t.peer, name: t.peer_name.clone(), text: text.clone() });
        t.restart_at(t.bytes, 0);
        proto::send(s, &Msg::Accept { have: vec![], done: vec![] }).await?;
        proto::send(s, &Msg::Complete).await?;
        let _ = s.finish();
        return Ok(());
    }
    t.set_place(saved.dest.clone());
    let (ee, tt, ff) = (e.clone(), t.clone(), folder.clone());
    let (job, have) = spawn_blocking(move || prepare(ee, tt, offer, saved, &ff)).await?.map_err(failed)?;
    let job = Arc::new(job);
    let mut log = OpenOptions::new().create(true).append(true).open(folder.join("done")).map_err(|e| failed(e.into()))?;
    let files = t.files;
    {
        let done = job.done.lock().unwrap_or_else(|e| e.into_inner());
        t.restart_at(done.iter().map(|i| job.offer.items[*i as usize].size).sum(), done.len());
    }
    let list = job.done.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().collect();
    proto::send(s, &Msg::Accept { have, done: list }).await?;
    t.run();
    e.emit(Event::Transfer(t.view()));
    let mut pause = t.local_pause.subscribe();
    if t.paused_here() {
        proto::send(s, &Msg::Pause).await?;
    }
    let mut tasks: JoinSet<Result<Got, End>> = JoinSet::new();
    let mut beat = tokio::time::interval(Duration::from_secs(1));
    while t.files_done.load(Relaxed) < files {
        tokio::select! {
            u = conn.accept_uni() => { let (job, u) = (job.clone(), u?); tasks.spawn(async move { take(&job, u).await }); }
            Some(g) = tasks.join_next() => match g.context("a worker stopped")?? {
                Got::Done(i, hash, name) => {
                    writeln!(log, "{i}\t{hash}\t{name}").map_err(|e| failed(e.into()))?;
                    job.done.lock().unwrap_or_else(|e| e.into_inner()).insert(i);
                    t.files_done.fetch_add(1, Relaxed);
                    proto::send(s, &Msg::FileDone { index: i }).await?;
                }
                Got::Damaged(i, counted) => {
                    t.bytes_done.fetch_sub(counted, Relaxed);
                    proto::send(s, &Msg::FileRetry { index: i }).await?;
                }
                Got::Nothing => {}
            },
            m = control.recv() => match m.context("connection lost")?? {
                Msg::Pause => t.pause_there(true),
                Msg::Resume => t.pause_there(false),
                Msg::Cancel => return Err(cancelled_there()),
                _ => return Err(anyhow!("unexpected message").into()),
            },
            r = pause.changed() => { r?; let on = *pause.borrow_and_update(); proto::send(s, if on { &Msg::Pause } else { &Msg::Resume }).await?; }
            _ = t.cancel.cancelled() => { tasks.shutdown().await; say_goodbye(s, conn).await; return Err(End::Over(State::Cancelled, None)) }
            _ = beat.tick() => t.set_route(route::of(conn)),
        }
    }
    let j = job.clone();
    let (ee, ff) = (e.clone(), folder.clone());
    spawn_blocking(move || folders(&j).map(|_| record(&ee, &j, &ff))).await?.map_err(failed)?;
    drop(log);
    forget(&folder);
    proto::send(s, &Msg::Complete).await?;
    let _ = s.finish();
    Ok(())
}

/// Finds out what is there already, and reserves names for new folders
fn prepare(e: Engine, t: Arc<Transfer>, offer: Offer, mut saved: Saved, folder: &Path) -> Result<(Job, Vec<Have>)> {
    let dest = saved.dest.clone();
    fs::create_dir_all(&dest).with_context(|| format!("cannot use {}", dest.display()))?;
    fs::create_dir_all(folder)?;
    let partial = dest.join(PARTIAL).join(folder.file_name().context("no name")?);
    fs::create_dir_all(&partial).with_context(|| format!("cannot write to {}", dest.display()))?;
    let names = names::plan(&offer.items);
    let mut done: HashSet<u32> =
        fs::read_to_string(folder.join("done")).unwrap_or_default().lines().filter_map(|l| l.split('\t').next()?.parse().ok()).filter(|i| (*i as usize) < offer.items.len()).collect();
    for (i, n) in offer.items.iter().zip(&names) {
        if (n.len() == 1 && i.kind == Kind::File) || saved.roots.contains_key(&n[0]) {
            continue;
        }
        let name = match saved.conflict {
            Conflict::Rename => free(&n[0], |x| fs::create_dir(dest.join(x)))?,
            _ => {
                fs::create_dir_all(dest.join(&n[0]))?;
                n[0].clone()
            }
        };
        saved.roots.insert(n[0].clone(), name);
    }
    write_json(&folder.join("state.json"), &saved)?;
    let job = Job { e, t, offer, names, saved, partial, marks: Mutex::default(), busy: Mutex::default(), done: Mutex::default() };
    let mut have = vec![];
    let mut need = 0u64;
    for (i, item) in job.offer.items.iter().enumerate().filter(|x| x.1.kind == Kind::File) {
        let n = i as u32;
        if done.contains(&n) {
            continue;
        }
        if job.saved.conflict == Conflict::Skip && job.target(i).exists() {
            done.insert(n);
            continue;
        }
        need = need.saturating_add(item.size);
        let Ok(f) = File::open(job.part(n)) else { continue };
        let len = f.metadata()?.len().min(item.size);
        if len == 0 {
            continue;
        }
        need = need.saturating_sub(len);
        let marks = measure(f, len)?;
        have.push(Have { index: n, marks: marks.iter().map(|(o, h)| (*o, *h.finalize().as_bytes())).collect() });
        job.marks.lock().unwrap_or_else(|e| e.into_inner()).insert(n, marks);
    }
    done.retain(|i| job.offer.items[*i as usize].kind == Kind::File);
    let room = fs4::available_space(&dest).unwrap_or(u64::MAX);
    ensure!(room > need, "not enough space: {} MB needed, {} MB free", need / 1_000_000 + 1, room / 1_000_000);
    *job.done.lock().unwrap_or_else(|e| e.into_inner()) = done;
    Ok((job, have))
}

fn measure(mut f: File, len: u64) -> Result<Vec<(u64, blake3::Hasher)>> {
    let step = len.div_ceil(MARKS).max(MAX_CHUNK as u64);
    let (mut h, mut at, mut out, mut buf) = (blake3::Hasher::new(), 0, vec![], vec![0; MAX_CHUNK]);
    while at < len {
        let to = (at + step).min(len);
        while at < to {
            let n = f.read(&mut buf[..((to - at).min(MAX_CHUNK as u64)) as usize])?;
            ensure!(n > 0, "a partial file became shorter");
            h.update(&buf[..n]);
            at += n as u64;
        }
        out.push((at, h.clone()));
    }
    Ok(out)
}

/// The first of "name", "name (1)", … that `make` can create
fn free<T>(name: &str, make: impl Fn(&str) -> std::io::Result<T>) -> Result<String> {
    for n in 0..100_000 {
        let x = names::numbered(name, n);
        match make(&x) {
            Ok(_) => return Ok(x),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("cannot create {x}")),
        }
    }
    Err(anyhow!("no free name for {name}"))
}

enum Got {
    /// With its hash, and the name it got
    Done(u32, String, String),
    /// With the bytes that were counted for it
    Damaged(u32, u64),
    /// The stream ended early: the connection is gone, or going
    Nothing,
}

struct Claim<'a>(&'a Job, u32);
impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.0.busy.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

async fn take(job: &Arc<Job>, mut r: RecvStream) -> Result<Got, End> {
    let failed = |err: anyhow::Error| End::Over(State::Failed, Some(format!("{err:#}")));
    macro_rules! get {
        ($b:expr) => {
            if r.read_exact($b).await.is_err() {
                return Ok(Got::Nothing);
            }
        };
    }
    let mut head = [0; 12];
    get!(&mut head);
    let index = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let mut at = u64::from_be_bytes(head[4..].try_into().unwrap_or_default());
    let item = job.offer.items.get(index as usize).filter(|i| i.kind == Kind::File).context("no such file").map_err(failed)?;
    let fresh = !job.done.lock().unwrap_or_else(|e| e.into_inner()).contains(&index) && job.busy.lock().unwrap_or_else(|e| e.into_inner()).insert(index);
    if !fresh {
        return Err(failed(anyhow!("a file was sent twice")));
    }
    let _claim = Claim(job, index);
    // A second try starts from nothing, whatever was there before
    let mark = job.marks.lock().unwrap_or_else(|e| e.into_inner()).remove(&index).and_then(|m| m.into_iter().find(|m| m.0 == at));
    let mut hash = match mark {
        Some((_, h)) => h,
        None if at == 0 => blake3::Hasher::new(),
        None => return Err(failed(anyhow!("a file starts at a place that was not agreed on"))),
    };
    let t = &job.t;
    t.set_current(&job.names[index as usize].join("/"));
    t.bytes_done.fetch_add(at, Relaxed);
    t.resumed.fetch_add(at, Relaxed);
    let part = job.part(index);
    let mut file = spawn_blocking(move || {
        let mut f = OpenOptions::new().create(true).truncate(false).write(true).open(part)?;
        f.set_len(at)?;
        f.seek(SeekFrom::Start(at))?;
        std::io::Result::Ok(f)
    })
    .await?
    .map_err(|e| failed(e.into()))?;
    loop {
        t.open().await; // paused: reading stops, and the sender soon has nowhere to put more
        let (mut len, mut want) = ([0; 4], [0; 32]);
        get!(&mut len);
        get!(&mut want);
        let n = u32::from_be_bytes(len) as usize;
        if n == 0 {
            if at != item.size || hash.finalize().as_bytes() != &want {
                return Ok(Got::Damaged(index, at));
            }
            break;
        }
        if n > MAX_CHUNK || at + n as u64 > item.size {
            return Err(failed(anyhow!("more was sent than announced")));
        }
        let mut data = vec![0; n];
        get!(&mut data);
        let (f, h, ok) = spawn_blocking(move || {
            hash.update(&data);
            let ok = hash.finalize().as_bytes() == &want; // a hash of everything so far: checks this chunk and its place
            if ok {
                file.write_all(&data)?;
            }
            std::io::Result::Ok((file, hash, ok))
        })
        .await?
        .map_err(|e| failed(anyhow!("cannot write: {e}")))?;
        (file, hash) = (f, h);
        if !ok {
            let _ = r.stop(1u32.into());
            return Ok(Got::Damaged(index, at));
        }
        at += n as u64;
        t.bytes_done.fetch_add(n as u64, Relaxed);
    }
    let j = job.clone();
    let name = spawn_blocking(move || place(&j, index, file)).await?.map_err(failed)?;
    Ok(Got::Done(index, hash.finalize().to_hex().to_string(), name))
}

fn time(ms: i64) -> Option<SystemTime> {
    let d = Duration::from_millis(ms.unsigned_abs());
    if ms < 0 { UNIX_EPOCH.checked_sub(d) } else { UNIX_EPOCH.checked_add(d) }
}

/// The only place where a received file becomes visible
fn place(job: &Job, index: u32, file: File) -> Result<String> {
    let i = index as usize;
    if let Some(m) = job.offer.items[i].modified.and_then(time) {
        let _ = file.set_modified(m);
    }
    if job.offer.items[i].size >= 1 << 20 {
        file.sync_all()?; // for small ones this would take longer than sending them again
    }
    drop(file);
    let to = job.target(i);
    let (dir, name) = (to.parent().context("no folder")?, to.file_name().context("no name")?.to_string_lossy().into_owned());
    fs::create_dir_all(dir)?;
    let holds = |x: &str| OpenOptions::new().write(true).create_new(true).open(dir.join(x));
    let name = if job.saved.conflict == Conflict::Overwrite && to.is_file() {
        // The old one makes room, but stays
        let old = (1..100_000).map(|n| names::numbered(&name, n)).find(|x| holds(x).is_ok()).context("no free name")?;
        fs::rename(&to, dir.join(&old)).with_context(|| format!("cannot keep the old {name}"))?;
        job.e.renamed(&to, &dir.join(&old));
        free(&name, holds)?
    } else {
        // The empty file holds the name, so that nothing that appears in between can be overwritten
        free(&name, holds)?
    };
    fs::rename(job.part(index), dir.join(&name)).with_context(|| format!("cannot create {name}"))?;
    Ok(name)
}

/// Tells the list of received files what arrived: single files, and folders as a whole
fn record(e: &Engine, job: &Job, folder: &Path) {
    let log = fs::read_to_string(folder.join("done")).unwrap_or_default();
    let got: HashMap<usize, (&str, &str)> = log.lines().filter_map(|l| l.split_once('\t')).filter_map(|(i, r)| Some((i.parse().ok()?, r.split_once('\t')?))).collect();
    let mut out = vec![];
    for (i, item) in job.offer.items.iter().enumerate().filter(|x| x.1.kind == Kind::File && job.names[x.0].len() == 1) {
        if let Some((hash, name)) = got.get(&i) {
            out.push(Arrived { path: job.saved.dest.join(name), sent: job.names[i][0].clone(), folder: false, files: 1, bytes: item.size, hash: Some(hash.to_string()) });
        }
    }
    let mut roots: Vec<_> = job.saved.roots.iter().collect();
    roots.sort();
    for (sent, name) in roots {
        let inside = || job.offer.items.iter().zip(&job.names).filter(|(i, n)| i.kind == Kind::File && n[0] == *sent);
        out.push(Arrived { path: job.saved.dest.join(name), sent: sent.clone(), folder: true, files: inside().count(), bytes: inside().map(|x| x.0.size).sum(), hash: None });
    }
    let new = e.arrived(&job.t.id, job.t.peer, &job.t.peer_name, &job.saved.dest, !job.saved.chosen, out);
    if let [one] = new.as_slice()
        && let Some(p) = one.path.parent()
    {
        job.t.set_place(p.into());
    }
}

/// Empty folders, and the dates of all of them: last, because every file that arrives changes them
fn folders(job: &Job) -> Result<()> {
    let dirs = || job.offer.items.iter().enumerate().filter(|x| x.1.kind == Kind::Dir);
    for (i, _) in dirs() {
        fs::create_dir_all(job.target(i))?;
    }
    #[cfg(unix)] // opening a folder for this needs special flags on Windows
    for (i, d) in dirs().collect::<Vec<_>>().into_iter().rev() {
        if let (Some(m), Ok(f)) = (d.modified.and_then(time), File::open(job.target(i))) {
            let _ = f.set_modified(m);
        }
    }
    Ok(())
}
