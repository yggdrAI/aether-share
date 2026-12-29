//! One engine for each device. Apps talk only to this: they call it, and listen to its events.
use crate::discovery::{BEACON_LOST, Discovery, Found, Me, Via, short_text};
use crate::library::{Item, Rule};
use crate::proto::{self, Hello, Msg, Offer};
use crate::queue::Queue;
use crate::route::{self, Route};
use crate::store::{Config, Entry, Internet, Peer, Store, now};
use crate::ticket::Ticket;
use crate::transfer::{Limiter, New, State, Transfer, View};
use crate::update::{Source, Update};
use crate::{pair, receive, send};
use anyhow::{Context, Result, bail, ensure};
use iroh::address_lookup::memory::MemoryLookup;
use iroh::endpoint::{Connection, IncomingAddr, QuicTransportConfig, RecvStream, SendStream, VarInt, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, TransportAddr};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore, broadcast, mpsc, oneshot};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

pub type Key = (EndpointId, String);
/// Held by the connection that works on a transfer
type Lane = Arc<tokio::sync::Mutex<()>>;
const HISTORY: usize = 1000;
const INVITATION: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum Event {
    /// The list of devices changed
    Devices,
    /// Somebody wants to send: call `Engine::answer`
    Offer(View),
    Transfer(View),
    /// The list of received files changed
    Items,
    /// Something about a new version changed
    Update,
    Text {
        peer: EndpointId,
        name: String,
        text: String,
    },
    /// Compare with the other screen, then call `Engine::answer_pair`
    PairCode {
        peer: EndpointId,
        name: String,
        code: String,
    },
    Paired {
        peer: EndpointId,
        name: String,
        ok: bool,
    },
}

#[derive(Clone, Debug)]
pub enum Answer {
    /// Into this folder, or the usual one
    Accept {
        folder: Option<PathBuf>,
    },
    Decline,
}

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    pub id: EndpointId,
    pub name: String,
    pub platform: String,
    pub online: bool,
    pub trusted: bool,
    pub favorite: bool,
    pub via: Vec<Via>,
    pub addrs: Vec<SocketAddr>,
}

#[derive(Clone)]
struct Near {
    name: String,
    platform: String,
    /// When each way last saw it, and where
    via: HashMap<Via, (Instant, Vec<SocketAddr>)>,
}

#[derive(Clone)]
pub struct Engine {
    pub(crate) inner: Arc<Inner>,
}
pub(crate) struct Inner {
    pub store: Store,
    pub limiter: Limiter,
    pub queue: Arc<Queue>,
    /// Held while a pairing question from outside is on the screen
    pub pairing: tokio::sync::Mutex<()>,
    endpoint: Mutex<Endpoint>,
    /// Rings when settings put a new endpoint in place
    rebound: Notify,
    lookup: MemoryLookup,
    config: Mutex<Config>,
    peers: Mutex<Vec<Peer>>,
    history: Mutex<Vec<Entry>>,
    pub items: Mutex<Vec<Item>>,
    pub moving: Mutex<()>,
    pub update: Mutex<Update>,
    pub source: Mutex<Source>,
    pub updating: tokio::sync::Mutex<()>,
    near: Mutex<HashMap<EndpointId, Near>>,
    transfers: Mutex<Vec<Arc<Transfer>>>,
    lanes: Mutex<HashMap<Key, (Connection, Lane)>>,
    offers: Mutex<HashMap<String, (EndpointId, oneshot::Sender<Answer>)>>,
    pairs: Mutex<HashMap<EndpointId, oneshot::Sender<bool>>>,
    tokens: Mutex<Vec<([u8; 16], Instant)>>,
    knocks: Mutex<HashMap<IpAddr, (Instant, u32)>>,
    discovery: tokio::sync::Mutex<Option<Discovery>>,
    events: broadcast::Sender<Event>,
    stop: CancellationToken,
}

pub fn platform() -> &'static str {
    std::env::consts::OS
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Connects, and introduces both sides to each other
pub(crate) async fn open(e: &Engine, addr: EndpointAddr) -> Result<(Connection, SendStream, RecvStream, Hello)> {
    let id = addr.id;
    let conn = timeout(Duration::from_secs(15), e.endpoint().connect(addr, proto::ALPN)).await.context("the device does not answer")?.context("cannot connect")?;
    let (mut s, mut r) = conn.open_bi().await?;
    proto::send(&mut s, &e.hello()).await?;
    let Msg::Hello(h) = timeout(Duration::from_secs(10), proto::recv(&mut r, false)).await.context("the device does not answer")?? else { bail!("unexpected answer") };
    ensure!(h.version == proto::VERSION, "the other device has a version that does not fit");
    let h = Hello { name: short_text(&h.name), platform: short_text(&h.platform), ..h };
    e.met(id, &h, &conn);
    Ok((conn, s, r, h))
}

impl Engine {
    pub async fn start(dir: &Path, config: Option<Config>) -> Result<Self> {
        let store = Store::open(dir)?;
        let config = match config {
            Some(c) => c,
            None => store.load("config.json")?.unwrap_or_default(),
        };
        let key = store.key()?;
        let endpoint = bind(&config, key).await?;
        let lookup = MemoryLookup::new();
        endpoint.address_lookup()?.add(lookup.clone());
        receive::sweep(dir);
        let inner = Inner {
            limiter: Limiter::new(config.limit),
            queue: Queue::new(config.parallel),
            pairing: Default::default(),
            lookup,
            peers: Mutex::new(store.load("devices.json")?.unwrap_or_default()),
            history: Mutex::new(store.load("history.json").unwrap_or_default().unwrap_or_default()),
            items: Mutex::new(store.load("received.json").unwrap_or_default().unwrap_or_default()),
            moving: Default::default(),
            update: Default::default(),
            source: Default::default(),
            updating: Default::default(),
            near: Default::default(),
            transfers: Default::default(),
            lanes: Default::default(),
            offers: Default::default(),
            pairs: Default::default(),
            tokens: Default::default(),
            knocks: Default::default(),
            discovery: Default::default(),
            events: broadcast::channel(1024).0,
            stop: CancellationToken::new(),
            config: Mutex::new(config),
            store,
            endpoint: Mutex::new(endpoint),
            rebound: Notify::new(),
        };
        let e = Self { inner: Arc::new(inner) };
        for p in lock(&e.inner.peers).iter() {
            if let Some(a) = &p.addr {
                e.inner.lookup.add_endpoint_info(a.clone());
            }
        }
        tokio::spawn(e.clone().welcome());
        tokio::spawn(e.clone().watch());
        tokio::spawn(e.clone().daily());
        e.discover().await;
        Ok(e)
    }

    async fn discover(&self) {
        let mut d = self.inner.discovery.lock().await;
        *d = None;
        let c = self.config();
        if !c.discovery {
            return;
        }
        let port = |v6| self.endpoint().bound_sockets().iter().find(|a| a.is_ipv6() == v6).map_or(0, |a| a.port());
        let (tx, mut rx) = mpsc::channel(64);
        *d = Some(Discovery::start(Me { id: self.id(), name: c.name, platform: platform().into(), port: port(false), port6: port(true) }, tx));
        let e = self.clone();
        tokio::spawn(async move {
            while let Some(f) = tokio::select! { f = rx.recv() => f, _ = e.inner.stop.cancelled() => None } {
                e.found(f);
            }
        });
    }

    fn found(&self, f: Found) {
        let mut near = lock(&self.inner.near);
        let (id, changed) = match f {
            Found::Here { id, name, platform, addrs, via } => {
                if near.len() >= 256 && !near.contains_key(&id) {
                    return; // more than any real network has
                }
                let new = !near.contains_key(&id);
                let n = near.entry(id).or_insert_with(|| Near { name: String::new(), platform: String::new(), via: HashMap::new() });
                let old = (n.name.clone(), n.addrs());
                (n.name, n.platform) = (name, platform);
                n.via.insert(via, (Instant::now(), addrs));
                (id, new || old != (n.name.clone(), n.addrs()))
            }
            Found::Gone { id, via } => {
                let Some(n) = near.get_mut(&id) else { return };
                n.via.remove(&via);
                if n.via.is_empty() {
                    near.remove(&id);
                }
                (id, true)
            }
        };
        let addrs = near.get(&id).map(|n| n.addrs()).unwrap_or_default();
        drop(near);
        if !addrs.is_empty() {
            // The newest addresses, and the last one that worked in case these do not
            let last = lock(&self.inner.peers).iter().find(|p| p.id == id).and_then(|p| p.addr.clone());
            let all = addrs.into_iter().map(TransportAddr::Ip).chain(last.into_iter().flat_map(|a| a.addrs));
            self.inner.lookup.set_endpoint_info(EndpointAddr::from_parts(id, all));
        }
        if changed {
            self.emit(Event::Devices);
        }
    }

    /// Everybody who connects comes through here
    async fn welcome(self) {
        let room = Arc::new(Semaphore::new(64));
        loop {
            let endpoint = self.endpoint();
            let Some(i) = (tokio::select! { i = endpoint.accept() => i, _ = self.inner.stop.cancelled() => return }) else {
                // Closed, because another one takes its place
                tokio::select! { _ = self.inner.rebound.notified() => continue, _ = self.inner.stop.cancelled() => return }
            };
            if let IncomingAddr::Ip(a) = i.remote_addr()
                && !self.may_knock(a.ip())
            {
                i.refuse();
                continue;
            }
            let Ok(seat) = room.clone().try_acquire_owned() else {
                i.refuse();
                continue;
            };
            let e = self.clone();
            tokio::spawn(async move {
                let _seat = seat;
                let r = async {
                    let conn = timeout(Duration::from_secs(15), i).await??;
                    e.serve(conn).await
                };
                if let Err(err) = r.await {
                    tracing::debug!("incoming connection: {err:#}");
                }
            });
        }
    }
    /// 60 connections in 10 seconds are plenty for one address
    fn may_knock(&self, ip: IpAddr) -> bool {
        let mut k = lock(&self.inner.knocks);
        if k.len() > 1024 {
            k.retain(|_, v| v.0.elapsed() < Duration::from_secs(10));
        }
        let v = k.entry(ip).or_insert((Instant::now(), 0));
        if v.0.elapsed() > Duration::from_secs(10) {
            *v = (Instant::now(), 0);
        }
        v.1 += 1;
        v.1 <= 60
    }

    async fn serve(&self, conn: Connection) -> Result<()> {
        let id = conn.remote_id();
        if lock(&self.inner.peers).iter().any(|p| p.id == id && p.blocked) {
            conn.close(1u32.into(), b"");
            return Ok(());
        }
        let step = Duration::from_secs(10);
        let (mut s, mut r) = timeout(step, conn.accept_bi()).await??;
        let Msg::Hello(h) = timeout(step, proto::recv(&mut r, false)).await?? else { bail!("no greeting") };
        proto::send(&mut s, &self.hello()).await?;
        ensure!(h.version == proto::VERSION, "version {} does not fit", h.version);
        let h = Hello { name: short_text(&h.name), platform: short_text(&h.platform), ..h };
        self.met(id, &h, &conn);
        match timeout(Duration::from_secs(60), proto::recv(&mut r, true)).await?? {
            Msg::Ping => {
                proto::send(&mut s, &Msg::Pong).await?;
                let _ = timeout(step, conn.closed()).await;
                Ok(())
            }
            Msg::PairCommit { hash } => pair::answer(self, conn, s, r, h, hash).await,
            Msg::PairToken { token } => pair::token(self, conn, s, h, token).await,
            Msg::Offer(o) => receive::run(self, conn, s, r, h, o).await,
            _ => bail!("unexpected message"),
        }
    }

    /// Speeds, and devices that went quiet
    async fn watch(self) {
        let mut beat = tokio::time::interval(Duration::from_millis(500));
        beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last: HashMap<String, (State, u64)> = HashMap::new();
        loop {
            tokio::select! { _ = beat.tick() => {}, _ = self.inner.stop.cancelled() => return }
            let all = lock(&self.inner.transfers).clone();
            for t in all.iter().filter(|t| !t.state().over()) {
                t.tick();
                let v = t.view();
                // Nothing is sent, and nobody has to wake up, while nothing happens
                if last.insert(v.id.clone(), (v.state, v.bytes_done)) != Some((v.state, v.bytes_done)) || v.state == State::Running {
                    self.emit(Event::Transfer(v));
                }
            }
            last.retain(|id, _| all.iter().any(|t| t.id == *id && !t.state().over()));
            for via in [Via::Broadcast, Via::Link] {
                let gone: Vec<EndpointId> = lock(&self.inner.near).iter().filter(|(_, n)| n.via.get(&via).is_some_and(|v| v.0.elapsed() > BEACON_LOST)).map(|(id, _)| *id).collect();
                for id in gone {
                    self.found(Found::Gone { id, via });
                }
            }
        }
    }

    // ---- this device
    /// Trusts the usual authorities, for the few things that are fetched from the web
    pub(crate) fn tls(&self) -> rustls::ClientConfig {
        self.endpoint().tls_config().clone()
    }
    fn endpoint(&self) -> Endpoint {
        lock(&self.inner.endpoint).clone()
    }
    /// Takes new port and internet settings into use. Running transfers lose their connection, and go on over the new one.
    async fn rebind(&self) -> Result<()> {
        let _ = timeout(Duration::from_secs(3), self.endpoint().close()).await;
        let new = bind(&self.config(), self.inner.store.key()?).await?;
        new.address_lookup()?.add(self.inner.lookup.clone());
        *lock(&self.inner.endpoint) = new;
        self.inner.rebound.notify_one();
        self.discover().await;
        Ok(())
    }
    /// For systems that do not tell programs about it (Android): this device is in another network now
    pub async fn network_changed(&self) {
        self.endpoint().network_change().await;
        self.discover().await;
    }
    /// Waits, but not for ever, until this device can be reached from outside, if it is meant to be
    pub async fn reachable(&self) -> bool {
        self.config().internet == Internet::Off || timeout(Duration::from_secs(8), self.endpoint().online()).await.is_ok()
    }
    pub fn id(&self) -> EndpointId {
        self.endpoint().id()
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }
    pub(crate) fn emit(&self, e: Event) {
        let _ = self.inner.events.send(e);
    }
    fn hello(&self) -> Msg {
        Msg::Hello(Hello { version: proto::VERSION, name: self.config().name, platform: platform().into() })
    }
    pub fn config(&self) -> Config {
        lock(&self.inner.config).clone()
    }
    /// Everything counts at once
    pub async fn set_config(&self, c: Config) -> Result<()> {
        ensure!(!c.name.trim().is_empty(), "a device needs a name");
        ensure!(c.downloads.is_absolute(), "the folder needs a full path");
        c.organize.rules.iter().try_for_each(Rule::check)?;
        if let Internet::Relay(u) = &c.internet {
            ensure!(u.starts_with("https://") && u.parse::<iroh::RelayUrl>().is_ok(), "the relay's address has to look like https://relay.example.org");
        }
        self.inner.store.save("config.json", &c)?;
        let old = std::mem::replace(&mut *lock(&self.inner.config), c.clone());
        self.inner.limiter.set(c.limit);
        self.inner.queue.set_max(c.parallel);
        if (old.port, &old.internet) != (c.port, &c.internet) {
            self.rebind().await?;
        } else if (&old.name, old.discovery) != (&c.name, c.discovery) {
            self.discover().await;
        }
        Ok(())
    }
    /// Where this device can be reached right now
    pub fn addr(&self) -> EndpointAddr {
        let endpoint = self.endpoint();
        let mut a = endpoint.addr();
        let ports = endpoint.bound_sockets();
        for i in if_addrs::get_if_addrs().unwrap_or_default() {
            let ip = i.ip();
            let far = !ip.is_loopback() && !matches!(ip, IpAddr::V6(v) if v.is_unicast_link_local());
            if let (true, Some(p)) = (far, ports.iter().find(|p| p.is_ipv4() == ip.is_ipv4())) {
                a = a.with_ip_addr((ip, p.port()).into());
            }
        }
        a
    }

    // ---- other devices
    /// Nearby ones, and trusted ones that are away
    pub fn devices(&self) -> Vec<Device> {
        let near = lock(&self.inner.near).clone();
        let peers = lock(&self.inner.peers).clone();
        let known: HashMap<EndpointId, &Peer> = peers.iter().map(|p| (p.id, p)).collect();
        let ids: HashSet<EndpointId> = near.keys().copied().chain(peers.iter().filter(|p| p.trusted || p.favorite).map(|p| p.id)).collect();
        let mut out: Vec<Device> = ids
            .into_iter()
            .filter(|id| !known.get(id).is_some_and(|p| p.blocked))
            .map(|id| {
                let (n, p) = (near.get(&id), known.get(&id));
                Device {
                    id,
                    name: n.map(|n| n.name.clone()).or(p.map(|p| p.name.clone())).unwrap_or_default(),
                    platform: n.map(|n| n.platform.clone()).or(p.map(|p| p.platform.clone())).unwrap_or_default(),
                    online: n.is_some(),
                    trusted: p.is_some_and(|p| p.trusted),
                    favorite: p.is_some_and(|p| p.favorite),
                    via: n.map(|n| n.via.keys().copied().collect()).unwrap_or_default(),
                    addrs: n.map(Near::addrs).unwrap_or_default(),
                }
            })
            .collect();
        out.sort_by_key(|d| (!d.favorite, !d.online, d.name.to_lowercase(), d.id));
        out
    }
    pub async fn refresh(&self) {
        if let Some(d) = &*self.inner.discovery.lock().await {
            d.refresh().await;
        }
    }
    /// For networks where devices cannot find each other: asks this address
    pub async fn ask_address(&self, ip: IpAddr) -> Result<Device> {
        let find = || self.devices().into_iter().find(|d| d.addrs.iter().any(|a| a.ip() == ip));
        for _ in 0..6 {
            match &*self.inner.discovery.lock().await {
                Some(d) => d.ask(ip).await?,
                None => bail!("discovery is switched off"),
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            if let Some(d) = find() {
                return Ok(d);
            }
        }
        bail!("no Aether Share at {ip}")
    }
    /// Remembers where a device is, for example from an invitation
    pub fn learn(&self, addr: EndpointAddr) {
        self.inner.lookup.add_endpoint_info(addr);
    }
    /// Which way a connection takes, and how quick it answers
    pub async fn check(&self, id: EndpointId) -> Result<Route> {
        let (conn, mut s, mut r, _) = open(self, EndpointAddr::new(id)).await?;
        proto::send(&mut s, &Msg::Ping).await?;
        let _ = timeout(Duration::from_secs(5), proto::recv(&mut r, false)).await??;
        let way = route::of(&conn);
        conn.close(0u32.into(), b"done");
        Ok(way)
    }
    fn met(&self, id: EndpointId, h: &Hello, conn: &Connection) {
        let direct: Vec<TransportAddr> = conn.paths().iter().filter(|p| p.is_ip()).map(|p| p.remote_addr().clone()).collect();
        let mut peers = lock(&self.inner.peers);
        let Some(p) = peers.iter_mut().find(|p| p.id == id) else { return };
        (p.name, p.platform, p.seen) = (h.name.clone(), h.platform.clone(), now());
        if !direct.is_empty() {
            p.addr = Some(EndpointAddr::from_parts(id, direct));
        }
        self.save_peers(&peers);
    }
    fn save_peers(&self, p: &[Peer]) {
        if let Err(e) = self.inner.store.save("devices.json", &p) {
            tracing::error!("{e:#}");
        }
    }
    pub(crate) fn name_of(&self, id: EndpointId, said: &str) -> String {
        lock(&self.inner.peers).iter().find(|p| p.id == id).map_or_else(|| said.into(), |p| p.name.clone())
    }
    pub fn peers(&self) -> Vec<Peer> {
        lock(&self.inner.peers).clone()
    }
    /// Changes what is remembered about a device: trust, automatic acceptance, favourite, blocked
    pub fn update_peer(&self, id: EndpointId, change: impl FnOnce(&mut Peer)) {
        let near = lock(&self.inner.near).get(&id).cloned();
        let mut peers = lock(&self.inner.peers);
        let at = peers.iter().position(|p| p.id == id).unwrap_or_else(|| {
            let (name, platform) = near.map_or_else(|| (id.fmt_short().to_string(), String::new()), |n| (n.name, n.platform));
            peers.push(Peer { id, name, platform, auto_accept: false, favorite: false, blocked: false, trusted: false, added: now(), seen: 0, addr: None });
            peers.len() - 1
        });
        change(&mut peers[at]);
        peers[at].auto_accept &= peers[at].trusted; // never without having paired
        self.save_peers(&peers);
        drop(peers);
        self.emit(Event::Devices);
    }
    pub(crate) fn trust(&self, id: EndpointId, name: &str, platform: &str) {
        self.update_peer(id, |p| (p.trusted, p.blocked, p.name, p.platform, p.seen) = (true, false, name.into(), platform.into(), now()));
    }
    /// Takes trust back. Running transfers with it end too.
    pub fn forget(&self, id: EndpointId) {
        let mut peers = lock(&self.inner.peers);
        peers.retain(|p| p.id != id);
        self.save_peers(&peers);
        drop(peers);
        lock(&self.inner.transfers).iter().filter(|t| t.peer == id).for_each(|t| t.cancel.cancel());
        self.emit(Event::Devices);
    }
    pub(crate) fn auto_accepts(&self, id: EndpointId) -> bool {
        lock(&self.inner.peers).iter().any(|p| p.id == id && p.trusted && p.auto_accept && !p.blocked)
    }

    // ---- pairing
    /// Shows a code on both devices; the result comes as an event
    pub async fn pair(&self, id: EndpointId) -> Result<()> {
        pair::start(self, id).await
    }
    pub fn answer_pair(&self, id: EndpointId, ok: bool) {
        if let Some(tx) = lock(&self.inner.pairs).remove(&id) {
            let _ = tx.send(ok);
        }
    }
    pub(crate) fn ask_pair(&self, peer: EndpointId, name: &str, code: String) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        lock(&self.inner.pairs).insert(peer, tx);
        self.emit(Event::PairCode { peer, name: name.into(), code });
        rx
    }
    pub(crate) fn pair_over(&self, peer: EndpointId) {
        lock(&self.inner.pairs).remove(&peer);
    }
    /// For a QR code or link. With `pairing`, whoever shows up with it within five minutes is trusted, once.
    pub fn invite(&self, pairing: bool) -> Ticket {
        let token = pairing.then(rand::random::<[u8; 16]>);
        if let Some(t) = token {
            let mut l = lock(&self.inner.tokens);
            l.retain(|t| t.1.elapsed() < INVITATION);
            l.push((t, Instant::now()));
        }
        Ticket { version: 1, addr: self.addr(), name: self.config().name, token }
    }
    pub(crate) fn use_token(&self, token: &[u8; 16]) -> bool {
        let mut l = lock(&self.inner.tokens);
        l.retain(|t| t.1.elapsed() < INVITATION);
        // Compared through a hash, which takes equally long however much of it matches
        let at = l.iter().position(|t| blake3::hash(&t.0) == blake3::hash(token));
        at.map(|i| l.remove(i)).is_some()
    }
    /// Takes an invitation: learns the address, and pairs if it carries a secret
    pub async fn join(&self, t: &Ticket) -> Result<EndpointId> {
        ensure!(t.addr.id != self.id(), "this is this device's own code");
        self.learn(t.addr.clone());
        if let Some(k) = t.token {
            pair::join(self, t.addr.clone(), k).await?;
        }
        Ok(t.addr.id)
    }

    // ---- transfers
    pub async fn send_files(&self, to: EndpointId, paths: Vec<PathBuf>) -> Result<String> {
        let (items, sources) = tokio::task::spawn_blocking(move || send::scan(&paths)).await??;
        // The same files to the same device give the same number: sent again, they go on instead of arriving twice
        let id = self.number(to, &serde_json::to_vec(&items)?);
        self.queue_up(to, Offer { id, items, text: None }, sources)
    }
    /// For systems that hand out open files instead of paths (Android): the place of each in what is sent, and nothing for a folder
    #[cfg(unix)]
    pub fn send_open(&self, to: EndpointId, files: Vec<(Vec<String>, Option<Arc<std::fs::File>>)>) -> Result<String> {
        let (items, sources) = send::scan_open(files)?;
        let id = self.number(to, &serde_json::to_vec(&items)?);
        self.queue_up(to, Offer { id, items, text: None }, sources)
    }
    pub fn send_text(&self, to: EndpointId, text: String) -> Result<String> {
        let id = self.number(to, &rand::random::<[u8; 16]>());
        self.queue_up(to, Offer { id, items: vec![], text: Some(text) }, vec![])
    }
    fn number(&self, to: EndpointId, what: &[u8]) -> String {
        let mut h = blake3::Hasher::new_derive_key("aether-share/1 transfer id");
        h.update(self.id().as_bytes()).update(to.as_bytes()).update(what);
        h.finalize().to_hex()[..32].to_string()
    }
    fn queue_up(&self, to: EndpointId, offer: Offer, sources: Vec<send::Origin>) -> Result<String> {
        offer.check()?;
        ensure!(to != self.id(), "that is this device");
        let name = lock(&self.inner.near).get(&to).map(|n| n.name.clone());
        let title = offer.text.as_ref().map_or_else(|| receive::title(&offer), |_| "Text".into());
        let files = offer.items.iter().filter(|i| i.kind == proto::Kind::File).count();
        let t = Transfer::new(New {
            id: offer.id.clone(),
            incoming: false,
            peer: to,
            peer_name: self.name_of(to, &name.unwrap_or_else(|| to.fmt_short().to_string())),
            title,
            files,
            bytes: offer.total(),
            text: offer.text.clone(),
        });
        let t = Arc::new(t);
        {
            let mut all = lock(&self.inner.transfers);
            if all.iter().any(|o| o.id == t.id && !o.state().over()) {
                bail!("these files are on their way to this device already");
            }
            all.retain(|o| o.id != t.id);
            all.push(t.clone());
        }
        let id = t.id.clone();
        self.emit(Event::Transfer(t.view()));
        tokio::spawn(send::run(self.clone(), Arc::new(send::Job { t, offer, sources })));
        Ok(id)
    }
    pub fn transfers(&self) -> Vec<View> {
        lock(&self.inner.transfers).iter().map(|t| t.view()).collect()
    }
    pub(crate) fn transfer(&self, id: &str) -> Option<Arc<Transfer>> {
        lock(&self.inner.transfers).iter().find(|t| t.id == id).cloned()
    }
    pub(crate) fn add(&self, t: Arc<Transfer>) {
        let mut all = lock(&self.inner.transfers);
        all.retain(|o| o.id != t.id);
        all.push(t);
    }
    pub(crate) fn lane(&self, key: &Key, conn: &Connection) -> Lane {
        let mut l = lock(&self.inner.lanes);
        l.retain(|k, v| k == key || Arc::strong_count(&v.1) > 1);
        match l.get_mut(key) {
            Some(v) => {
                v.0.close(VarInt::from_u32(2), b"replaced");
                v.0 = conn.clone();
                v.1.clone()
            }
            None => {
                let m = Arc::new(tokio::sync::Mutex::new(()));
                l.insert(key.clone(), (conn.clone(), m.clone()));
                m
            }
        }
    }
    /// None if this device, or all of them together, asked too much already
    pub(crate) fn ask_offer(&self, t: &Arc<Transfer>) -> Option<oneshot::Receiver<Answer>> {
        let mut o = lock(&self.inner.offers);
        o.retain(|_, v| !v.1.is_closed());
        if o.values().filter(|v| v.0 == t.peer).count() >= 3 || o.len() >= 20 {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        o.insert(t.id.clone(), (t.peer, tx));
        drop(o);
        self.emit(Event::Offer(t.view()));
        Some(rx)
    }
    pub fn answer(&self, id: &str, a: Answer) -> Result<()> {
        let (_, tx) = lock(&self.inner.offers).remove(id).context("this offer is gone")?;
        tx.send(a).ok().context("this offer is gone")
    }
    pub(crate) fn over(&self, t: &Arc<Transfer>, s: State, why: Option<String>) {
        if !t.set(s, why) {
            return;
        }
        lock(&self.inner.offers).remove(&t.id);
        let v = t.view();
        self.emit(Event::Transfer(v.clone()));
        let state = serde_json::to_value(s).ok().and_then(|s| s.as_str().map(String::from)).unwrap_or_default();
        let entry = Entry {
            id: v.id,
            incoming: v.incoming,
            peer: v.peer,
            peer_name: v.peer_name,
            title: v.title,
            files: v.files,
            bytes: v.bytes,
            state,
            error: v.error,
            route: v.route.medium,
            started: t.started,
            ended: now(),
            place: v.place,
        };
        let mut h = lock(&self.inner.history);
        h.push(entry);
        let over = h.len().saturating_sub(HISTORY);
        h.drain(..over);
        if let Err(e) = self.inner.store.save("history.json", &*h) {
            tracing::error!("{e:#}");
        }
        // The list of running transfers does not grow for ever
        let mut all = lock(&self.inner.transfers);
        let ended: Vec<String> = all.iter().filter(|t| t.state().over()).map(|t| t.id.clone()).collect();
        let old: HashSet<&String> = ended.iter().take(ended.len().saturating_sub(50)).collect();
        all.retain(|t| !old.contains(&t.id));
    }
    pub fn pause(&self, id: &str, on: bool) -> Result<()> {
        let t = self.transfer(id).context("no such transfer")?;
        t.pause(on);
        self.emit(Event::Transfer(t.view()));
        Ok(())
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        self.transfer(id).context("no such transfer")?.cancel.cancel();
        Ok(())
    }
    /// Among those that wait: higher goes first
    pub fn prioritize(&self, id: &str, priority: i32) {
        self.inner.queue.prioritize(id, priority);
    }
    pub fn history(&self) -> Vec<Entry> {
        lock(&self.inner.history).clone()
    }
    pub fn clear_history(&self) -> Result<()> {
        let mut h = lock(&self.inner.history);
        h.clear();
        self.inner.store.save("history.json", &*h)
    }
    /// Tasks that wait must end with the engine, or it keeps its folder locked
    pub(crate) async fn stopping(&self) {
        self.inner.stop.cancelled().await;
    }
    /// Unfinished transfers stay on disk and go on when the files are sent again
    pub async fn shutdown(&self) {
        self.inner.stop.cancel();
        *self.inner.discovery.lock().await = None;
        let _ = timeout(Duration::from_secs(3), self.endpoint().close()).await;
    }
}

impl Near {
    fn addrs(&self) -> Vec<SocketAddr> {
        let mut v: Vec<SocketAddr> = self.via.values().flat_map(|v| v.1.clone()).collect();
        v.sort_by_key(|a| (a.is_ipv6(), *a));
        v.dedup();
        v
    }
}

async fn bind(c: &Config, key: iroh::SecretKey) -> Result<Endpoint> {
    let quic = || {
        QuicTransportConfig::builder()
            .max_concurrent_uni_streams(VarInt::from_u32(32))
            .max_concurrent_bidi_streams(VarInt::from_u32(4))
            // Enough for 1 Gbit/s with 250 ms delay; this also is the most a connection can hold in memory
            .stream_receive_window(VarInt::from_u32(32 << 20))
            .receive_window(VarInt::from_u32(48 << 20))
            .send_window(48 << 20)
            // Judges a path by its speed and delay. The usual CUBIC takes every lost packet for a jam, and crawls on Wi-Fi and far links
            .congestion_controller_factory(Arc::new(noq_proto::congestion::Bbr3Config::default()))
            .keep_alive_interval(Duration::from_secs(4))
            .max_idle_timeout(Some(VarInt::from_u32(15_000).into()))
            .build()
    };
    let mut last = None;
    for port in [c.port, 0] {
        let b = match &c.internet {
            Internet::Off => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled),
            Internet::Public => Endpoint::builder(presets::N0),
            Internet::Relay(u) => Endpoint::builder(presets::N0).relay_mode(RelayMode::custom([u.parse().context("the relay's address is not valid")?])),
        };
        let b = b.secret_key(key.clone()).alpns(vec![proto::ALPN.to_vec()]).transport_config(quic()).clear_ip_transports();
        let b = b.bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?.bind_addr(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)))?;
        match b.bind().await {
            Ok(e) => return Ok(e),
            Err(e) => last = Some(e),
        }
    }
    Err(last.context("no port")?).context("cannot open a network port")
}
