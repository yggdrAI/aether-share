//! The state of one transfer, shared by the tasks that do the work and whoever watches
use crate::route::Route;
use iroh::EndpointId;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Connecting,
    /// The other person has to agree first
    Waiting,
    Running,
    Paused,
    /// The connection was lost; what has arrived is kept
    Reconnecting,
    Done,
    Declined,
    Cancelled,
    Failed,
}
impl State {
    pub fn over(self) -> bool {
        matches!(self, Self::Done | Self::Declined | Self::Cancelled | Self::Failed)
    }
}

/// A copy of the state for showing
#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub id: String,
    pub incoming: bool,
    pub peer: EndpointId,
    pub peer_name: String,
    pub title: String,
    pub state: State,
    pub error: Option<String>,
    pub files: usize,
    pub files_done: usize,
    pub bytes: u64,
    pub bytes_done: u64,
    /// Bytes that did not have to be sent again
    pub resumed: u64,
    /// Bytes a second, smoothed
    pub speed: f64,
    pub seconds_left: Option<f64>,
    pub route: Route,
    /// The file being sent or received now
    pub current: String,
    pub text: Option<String>,
    pub place: Option<PathBuf>,
}

pub struct Transfer {
    pub id: String,
    pub incoming: bool,
    pub peer: EndpointId,
    pub peer_name: String,
    pub title: String,
    pub files: usize,
    pub bytes: u64,
    pub started: u64,
    pub files_done: AtomicUsize,
    pub bytes_done: AtomicU64,
    pub resumed: AtomicU64,
    pub cancel: CancellationToken,
    /// The person here, or there, cancelled
    paused_here: AtomicBool,
    paused_there: AtomicBool,
    gate: watch::Sender<bool>,
    /// Tells the task with the connection to pass a pause on
    pub local_pause: watch::Sender<bool>,
    inner: Mutex<Inner>,
}
struct Inner {
    state: State,
    error: Option<String>,
    route: Route,
    current: String,
    text: Option<String>,
    place: Option<PathBuf>,
    speed: f64,
    last: (Instant, u64),
}

pub struct New {
    pub id: String,
    pub incoming: bool,
    pub peer: EndpointId,
    pub peer_name: String,
    pub title: String,
    pub files: usize,
    pub bytes: u64,
    pub text: Option<String>,
}

impl Transfer {
    pub fn new(n: New) -> Self {
        let inner = Inner { state: State::Queued, error: None, route: Route::default(), current: String::new(), text: n.text, place: None, speed: 0.0, last: (Instant::now(), 0) };
        Self {
            id: n.id,
            incoming: n.incoming,
            peer: n.peer,
            peer_name: n.peer_name,
            title: n.title,
            files: n.files,
            bytes: n.bytes,
            started: crate::store::now(),
            files_done: 0.into(),
            bytes_done: 0.into(),
            resumed: 0.into(),
            cancel: CancellationToken::new(),
            paused_here: false.into(),
            paused_there: false.into(),
            gate: watch::channel(true).0,
            local_pause: watch::channel(false).0,
            inner: Mutex::new(inner),
        }
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn state(&self) -> State {
        self.lock().state
    }
    /// An ended transfer stays ended
    pub fn set(&self, s: State, error: Option<String>) -> bool {
        let mut i = self.lock();
        if i.state.over() {
            return false;
        }
        i.state = s;
        i.error = error;
        if s != State::Running {
            i.speed = 0.0;
        }
        true
    }
    pub fn set_route(&self, r: Route) {
        self.lock().route = r;
    }
    pub fn set_current(&self, n: &str) {
        n.clone_into(&mut self.lock().current);
    }
    pub fn set_place(&self, p: PathBuf) {
        self.lock().place = Some(p);
    }
    /// Starts counting at what is there already
    pub fn restart_at(&self, bytes: u64, files: usize) {
        self.bytes_done.store(bytes, Relaxed);
        self.files_done.store(files, Relaxed);
        self.resumed.store(bytes, Relaxed);
        self.lock().last = (Instant::now(), bytes);
    }

    pub fn pause(&self, on: bool) {
        self.paused_here.store(on, Relaxed);
        self.local_pause.send_replace(on);
        self.settle();
    }
    pub fn pause_there(&self, on: bool) {
        self.paused_there.store(on, Relaxed);
        self.settle();
    }
    pub fn paused_here(&self) -> bool {
        self.paused_here.load(Relaxed)
    }
    fn settle(&self) {
        let stop = self.paused_here.load(Relaxed) || self.paused_there.load(Relaxed);
        self.gate.send_replace(!stop);
        let mut i = self.lock();
        match (stop, i.state) {
            (true, State::Running) => {
                i.state = State::Paused;
                i.speed = 0.0;
            }
            (false, State::Paused) => {
                i.state = State::Running;
                i.last = (Instant::now(), self.bytes_done.load(Relaxed));
            }
            _ => {}
        }
    }
    /// Running, or paused if somebody wants it paused
    pub fn run(&self) {
        self.set(State::Running, None);
        self.settle();
    }
    /// Returns at once unless paused
    pub async fn open(&self) {
        let _ = self.gate.subscribe().wait_for(|o| *o).await;
    }

    /// Called at a steady pace; the speed follows with a time constant of about two seconds
    pub fn tick(&self) {
        let done = self.bytes_done.load(Relaxed);
        let mut i = self.lock();
        let dt = i.last.0.elapsed().as_secs_f64();
        if dt < 0.05 || i.state != State::Running {
            return;
        }
        let v = done.saturating_sub(i.last.1) as f64 / dt;
        let k = if i.speed == 0.0 { 1.0 } else { 1.0 - (-dt / 2.0).exp() };
        i.speed += (v - i.speed) * k;
        i.last = (Instant::now(), done);
    }

    pub fn view(&self) -> View {
        let done = self.bytes_done.load(Relaxed);
        let i = self.lock();
        View {
            id: self.id.clone(),
            incoming: self.incoming,
            peer: self.peer,
            peer_name: self.peer_name.clone(),
            title: self.title.clone(),
            state: i.state,
            error: i.error.clone(),
            files: self.files,
            files_done: self.files_done.load(Relaxed),
            bytes: self.bytes,
            bytes_done: done,
            resumed: self.resumed.load(Relaxed),
            speed: i.speed,
            seconds_left: (i.state == State::Running && i.speed > 1.0).then(|| self.bytes.saturating_sub(done) as f64 / i.speed),
            route: i.route.clone(),
            current: i.current.clone(),
            text: i.text.clone(),
            place: i.place.clone(),
        }
    }
}

/// Shares one sending speed among all transfers
pub struct Limiter {
    rate: AtomicU64,
    next: Mutex<Instant>,
}
impl Limiter {
    pub fn new(rate: u64) -> Self {
        Self { rate: rate.into(), next: Mutex::new(Instant::now()) }
    }
    pub fn set(&self, rate: u64) {
        self.rate.store(rate, Relaxed);
    }
    pub async fn take(&self, n: usize) {
        let rate = self.rate.load(Relaxed);
        if rate == 0 {
            return;
        }
        let at = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            let at = (*next).max(Instant::now());
            *next = at + Duration::from_secs_f64(n as f64 / rate as f64);
            at
        };
        tokio::time::sleep_until(at.into()).await;
    }
    /// Small pieces at low speeds, so that it flows instead of jumping
    pub fn chunk(&self, max: usize) -> usize {
        match self.rate.load(Relaxed) {
            0 => max,
            r => ((r / 10) as usize).clamp(4096, max),
        }
    }
}
