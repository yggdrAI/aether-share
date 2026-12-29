#![cfg(unix)]
//! What the Android app calls: the same commands that the desktop window uses, as JSON, and open files instead of paths.
//! Only `io.github.aether_share.Native` calls in here.
use aether_share_core::*;
use anyhow::{Context, Result, anyhow, bail, ensure};
use jni::JNIEnv;
use jni::objects::{JClass, JObject, JString};
use jni::sys::{jint, jstring};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::os::fd::{FromRawFd, OwnedFd};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tokio::runtime::Runtime;

/// The place of each file in what is sent; nothing for a folder
type Files = Vec<(Vec<String>, Option<Arc<File>>)>;

struct App {
    engine: Engine,
    listener: tokio::task::JoinHandle<()>,
}
#[derive(Default)]
struct Shown {
    pairs: HashMap<String, Value>,
    texts: Vec<Value>,
    given: Vec<String>,
    given_text: Option<String>,
    /// Chosen by the person, under the name the window knows them by
    files: HashMap<String, Files>,
    count: u64,
}
static APP: Mutex<Option<App>> = Mutex::new(None);
static SHOWN: OnceLock<Mutex<Shown>> = OnceLock::new();
static EVENTS: Mutex<Option<Receiver<String>>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn shown() -> MutexGuard<'static, Shown> {
    lock(SHOWN.get_or_init(Mutex::default))
}
fn runtime() -> Result<&'static Runtime> {
    static R: OnceLock<Option<Runtime>> = OnceLock::new();
    R.get_or_init(|| tokio::runtime::Builder::new_multi_thread().enable_all().build().ok()).as_ref().context("cannot start threads")
}
fn engine() -> Result<Engine> {
    lock(&APP).as_ref().map(|a| a.engine.clone()).context("the engine is not running")
}

fn start(dir: PathBuf, name: String, downloads: PathBuf) -> Result<()> {
    let mut app = lock(&APP);
    if app.is_some() {
        return Ok(());
    }
    let config = if dir.join("config.json").exists() { None } else { Some(Config { name, downloads, ..Config::default() }) };
    let engine = runtime()?.block_on(Engine::start(&dir, config.clone()))?;
    engine.set_source(update::Source { package: Some("android.apk".into()), watch: true, metered: true, ..Default::default() });
    if let Some(c) = config {
        runtime()?.block_on(engine.set_config(c))?;
    }
    let (tx, rx) = channel();
    *lock(&EVENTS) = Some(rx);
    let listener = runtime()?.spawn(listen(engine.clone(), tx));
    *app = Some(App { engine, listener });
    Ok(())
}
fn stop() -> Result<()> {
    if let Some(a) = lock(&APP).take() {
        a.listener.abort();
        runtime()?.block_on(a.engine.shutdown());
    }
    Ok(())
}

/// Passes events on, with what a notification should say
async fn listen(e: Engine, tx: Sender<String>) {
    use tokio::sync::broadcast::error::RecvError;
    let mut ev = e.subscribe();
    let mut told = String::new();
    loop {
        let x = match ev.recv().await {
            Ok(x) => x,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let note = match &x {
            Event::Offer(v) => {
                json!({ "kind": "offer", "id": v.id, "title": format!("{} wants to send {}", v.peer_name, v.title), "body": if e.peers().iter().any(|p| p.id == v.peer && p.trusted) { "Paired device" } else { "Not paired: this could be anybody using that name" } })
            }
            Event::PairCode { peer, name, code } => {
                shown().pairs.insert(peer.to_string(), json!({ "id": peer, "name": name, "code": code }));
                json!({ "kind": "ask", "id": peer, "title": format!("{name} wants to pair"), "body": "Open to compare the code" })
            }
            Event::Paired { peer, .. } => {
                shown().pairs.remove(&peer.to_string());
                Value::Null
            }
            Event::Text { peer, name, text } => {
                let mut s = shown();
                s.texts.insert(0, json!({ "name": name, "text": text }));
                s.texts.truncate(20);
                json!({ "kind": "text", "id": peer, "title": format!("Text from {name}"), "body": "Open to read it" })
            }
            Event::Transfer(v) if v.state == State::Done && v.text.is_none() => {
                json!({ "kind": "end", "id": v.id, "title": v.title, "body": if v.incoming { "Received and verified" } else { "Sent and verified" } })
            }
            Event::Transfer(v) if v.state == State::Failed => json!({ "kind": "end", "id": v.id, "title": v.title, "body": "The transfer failed" }),
            Event::Update => {
                let u = e.update();
                match u.release.filter(|r| matches!(u.now, update::Step::Ready { .. }) && r.version != told) {
                    Some(r) => {
                        told.clone_from(&r.version);
                        json!({ "kind": "end", "id": "update", "title": format!("Aether Share {} is ready", r.version), "body": "Open to install it" })
                    }
                    None => Value::Null,
                }
            }
            _ => Value::Null,
        };
        let live: Vec<View> = e.transfers().into_iter().filter(|t| !t.state.over()).collect();
        let (all, done) = live.iter().fold((0, 0), |a, t| (a.0 + t.bytes, a.1 + t.bytes_done));
        let share = (done * 100).checked_div(all).unwrap_or(0);
        let speed: f64 = live.iter().map(|t| t.speed).sum();
        if tx.send(json!({ "event": x, "note": note, "live": live.len(), "share": share, "speed": speed }).to_string()).is_err() {
            return;
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Args {
    device: String,
    transfer: String,
    address: String,
    code: String,
    text: Option<String>,
    to: Vec<String>,
    paths: Vec<String>,
    accept: bool,
    ok: bool,
    on: bool,
    index: usize,
    config: Option<Config>,
    change: Change,
    item: String,
    folder: Option<PathBuf>,
    delete: bool,
    ids: Vec<String>,
    rules: Vec<Rule>,
    /// A picture from the camera: brightness only, one byte for each point
    width: usize,
    data: String,
}
#[derive(Deserialize, Default)]
struct Change {
    auto_accept: Option<bool>,
    favorite: Option<bool>,
    blocked: Option<bool>,
}

async fn call(cmd: &str, a: Args) -> Result<Value> {
    let id = |s: &str| s.parse::<EndpointId>().map_err(|_| anyhow!("not a device"));
    if cmd == "scan" {
        return scan(a.width, &data_encoding::BASE64.decode(a.data.as_bytes())?).map(|c| json!(c));
    }
    let e = engine()?;
    match cmd {
        "state" => {
            let s = shown();
            return Ok(json!({
                "id": e.id(), "config": e.config(), "devices": e.devices(), "peers": e.peers(), "transfers": e.transfers(), "history": e.history(), "update": e.update(), "package": "apk",
                "addresses": e.addr().ip_addrs().map(|a| a.to_string()).collect::<Vec<_>>(),
                "pairs": s.pairs.values().collect::<Vec<_>>(), "texts": s.texts, "given": s.given, "given_text": s.given_text,
                "version": env!("CARGO_PKG_VERSION"), "platform": "android",
            }));
        }
        "refresh" => e.refresh().await,
        "network" => e.network_changed().await,
        "ask_address" => return Ok(json!(e.ask_address(a.address.trim().parse().context("this is not an IP address")?).await?)),
        "send_files" => {
            let mut files = Files::new();
            for p in &a.paths {
                files.extend(shown().files.get(p).context("choose the files again")?.iter().cloned());
            }
            for t in &a.to {
                e.send_open(id(t)?, files.clone())?;
            }
            let mut s = shown();
            s.files.retain(|k, _| !a.paths.contains(k));
            s.given.clear();
        }
        "drop_files" => shown().files.retain(|k, _| !a.paths.contains(k)),
        "send_text" => {
            for t in &a.to {
                e.send_text(id(t)?, a.text.clone().unwrap_or_default())?;
            }
        }
        "answer" => e.answer(&a.transfer, if a.accept { Answer::Accept { folder: None } } else { Answer::Decline })?,
        "pair" => e.pair(id(&a.device)?).await?,
        "answer_pair" => {
            shown().pairs.remove(&a.device);
            e.answer_pair(id(&a.device)?, a.ok);
        }
        "invite" => {
            let everywhere = e.reachable().await;
            let code = e.invite(true).encode()?;
            let svg = qrcode::QrCode::new(code.as_bytes())?.render::<qrcode::render::svg::Color>().min_dimensions(260, 260).build();
            return Ok(json!({ "code": code, "svg": svg, "everywhere": everywhere }));
        }
        "join" => drop(e.join(&Ticket::decode(&a.code)?).await?),
        "update_peer" => e.update_peer(id(&a.device)?, |p| {
            p.auto_accept = a.change.auto_accept.unwrap_or(p.auto_accept);
            p.favorite = a.change.favorite.unwrap_or(p.favorite);
            p.blocked = a.change.blocked.unwrap_or(p.blocked);
        }),
        "forget" => e.forget(id(&a.device)?),
        "check" => return Ok(json!(e.check(id(&a.device)?).await?)),
        "pause" => e.pause(&a.transfer, a.on)?,
        "cancel" => e.cancel(&a.transfer)?,
        "first" => e.prioritize(&a.transfer, 1),
        "set_config" => e.set_config(a.config.context("no settings")?).await?,
        "clear_history" => e.clear_history()?,
        "items" => return Ok(json!(e.items())),
        "item" => {
            let i = e.item(&a.item)?;
            return Ok(json!({ "path": i.path, "opens": i.opens(), "folder": i.path.is_dir() }));
        }
        "preview" => return Ok(json!(e.preview(&a.rules)?)),
        "sort" => {
            let (moved, problems) = e.sort(&a.ids);
            return Ok(json!({ "moved": moved, "problems": problems }));
        }
        "move_item" => return Ok(json!(e.move_item(&a.item, &a.folder.context("a folder is needed")?)?)),
        "put_back" => return Ok(json!(e.put_back(&a.item)?)),
        "remove_item" => e.remove_item(&a.item, a.delete)?,
        "clear_items" => e.clear_items(),
        "metered" => e.set_metered(a.on),
        "check_update" => e.check_update().await?,
        "load_update" => drop(e.load_update().await?),
        "ready_update" => {
            ensure!(e.transfers().iter().all(|t| t.state.over()), "a transfer is running. Install when it has ended");
            return Ok(json!(e.ready_update().await?));
        }
        "update_failed" => e.update_failed(a.text.unwrap_or_default()),
        "drop_text" => {
            let mut s = shown();
            if a.index < s.texts.len() {
                s.texts.remove(a.index);
            }
        }
        "give" => {
            let mut s = shown();
            (s.given, s.given_text) = (a.paths, a.text);
        }
        "drop_given" => {
            let mut s = shown();
            (s.given, s.given_text) = (vec![], None);
        }
        _ => bail!("unknown command {cmd}"),
    }
    Ok(Value::Null)
}

/// An invitation in a picture. Other codes are none of our business
fn scan(width: usize, light: &[u8]) -> Result<Option<String>> {
    ensure!(width > 0 && width <= 4096 && light.len().is_multiple_of(width) && light.len() <= 1 << 24, "not a picture");
    let mut p = rqrr::PreparedImage::prepare_from_greyscale(width, light.len() / width, |x, y| light[y * width + x]);
    Ok(p.detect_grids().into_iter().filter_map(|g| g.decode().ok()).map(|d| d.1).find(|c| Ticket::decode(c).is_ok()))
}

/// `names` has the place of each file as a list, `fds` belong to this function from now on
fn add(names: &str, fds: &[jint]) -> Result<String> {
    // SAFETY: the app detached each of them for us just now, and does not touch them again
    let fds: Vec<Option<OwnedFd>> = fds.iter().map(|f| (*f >= 0).then(|| unsafe { OwnedFd::from_raw_fd(*f) })).collect();
    let names: Vec<Vec<String>> = serde_json::from_str(names)?;
    ensure!(names.len() == fds.len() && names.first().is_some_and(|n| !n.is_empty()), "nothing was chosen");
    let mut s = shown();
    s.count += 1;
    let key = format!("{}/{}", s.count, names[0][0]);
    s.files.insert(key.clone(), names.into_iter().zip(fds).map(|(n, f)| (n, f.map(|f| Arc::new(File::from(f))))).collect());
    Ok(key)
}

/// Nothing may unwind into Java. The answer is {"ok": …} or {"error": "…"}
fn answer(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> Result<Value>) -> jstring {
    let r = catch_unwind(AssertUnwindSafe(|| f(env))).unwrap_or_else(|_| Err(anyhow!("something went wrong inside")));
    let out = match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    };
    env.new_string(out.to_string()).map_or(std::ptr::null_mut(), JString::into_raw)
}
fn text(env: &mut JNIEnv, s: &JString) -> Result<String> {
    Ok(env.get_string(s)?.into())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_aether_1share_Native_start(mut env: JNIEnv, _: JClass, context: JObject, dir: JString, name: JString, downloads: JString) -> jstring {
    answer(&mut env, |env| {
        static ONCE: OnceLock<()> = OnceLock::new();
        if ONCE.get().is_none() {
            let (vm, context) = (env.get_java_vm()?, env.new_global_ref(&context)?);
            // SAFETY: both stay valid until the process ends, because the reference is given up on purpose
            #[cfg(target_os = "android")]
            unsafe {
                iroh::dns::install_android_jni_context(vm.get_java_vm_pointer().cast(), context.as_obj().as_raw().cast());
            }
            std::mem::forget((vm, context));
            let _ = ONCE.set(());
        }
        let (dir, name, downloads) = (text(env, &dir)?, text(env, &name)?, text(env, &downloads)?);
        start(dir.into(), name, downloads.into()).map(|_| Value::Null)
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_aether_1share_Native_stop(mut env: JNIEnv, _: JClass) -> jstring {
    answer(&mut env, |_| stop().map(|_| Value::Null))
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_aether_1share_Native_call(mut env: JNIEnv, _: JClass, cmd: JString, args: JString) -> jstring {
    answer(&mut env, |env| {
        let (cmd, args) = (text(env, &cmd)?, text(env, &args)?);
        runtime()?.block_on(call(&cmd, serde_json::from_str(&args)?))
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_aether_1share_Native_add(mut env: JNIEnv, _: JClass, names: JString, fds: jni::objects::JIntArray) -> jstring {
    answer(&mut env, |env| {
        let mut list = vec![0; env.get_array_length(&fds)? as usize];
        env.get_int_array_region(&fds, 0, &mut list)?;
        let names = text(env, &names)?;
        add(&names, &list).map(|k| json!(k))
    })
}
/// Waits for the next event; null once the engine was stopped
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_aether_1share_Native_next(env: JNIEnv, _: JClass) -> jstring {
    let r = catch_unwind(|| lock(&EVENTS).as_ref().and_then(|r| r.recv().ok())).ok().flatten();
    r.and_then(|s| env.new_string(s).ok()).map_or(std::ptr::null_mut(), JString::into_raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The page is the same as on the desktop, and says null for what it leaves out
    #[test]
    fn understands_the_page() {
        for ok in [true, false] {
            let a: Args = serde_json::from_value(json!({ "transfer": "x", "accept": ok, "folder": null })).unwrap();
            assert!(a.accept == ok && a.folder.is_none());
        }
        let a: Args = serde_json::from_value(json!({ "item": "x", "folder": "Trips/Italy" })).unwrap();
        assert_eq!(a.folder, Some("Trips/Italy".into()));
    }
}
