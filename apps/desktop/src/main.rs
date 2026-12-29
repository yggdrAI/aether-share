#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! The desktop app: a window and a tray icon around the engine. The window gets the whole state as JSON and draws it.
use aether_share_core::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, RunEvent, State as Held, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

#[derive(Default)]
struct App {
    /// Pairing questions and texts that wait for the person
    pairs: Mutex<HashMap<String, Value>>,
    texts: Mutex<Vec<Value>>,
    /// Files given on the command line, or by a file manager
    given: Mutex<Vec<PathBuf>>,
}
type Out<T = ()> = Result<T, String>;

fn say<T>(r: anyhow::Result<T>) -> Out<T> {
    r.map_err(|e| format!("{e:#}"))
}
fn id(s: &str) -> Out<EndpointId> {
    s.parse().map_err(|_| "not a device".into())
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
fn state(app: AppHandle, e: Held<'_, Engine>, a: Held<'_, App>) -> Value {
    json!({
        "id": e.id(), "config": e.config(), "devices": e.devices(), "peers": e.peers(), "transfers": e.transfers(), "history": e.history(), "update": e.update(), "package": package().map(|p| p.0),
        "addresses": e.addr().ip_addrs().map(|a| a.to_string()).collect::<Vec<_>>(),
        "pairs": lock(&a.pairs).values().collect::<Vec<_>>(), "texts": *lock(&a.texts), "given": *lock(&a.given),
        "autostart": app.autolaunch().is_enabled().unwrap_or(false), "version": env!("CARGO_PKG_VERSION"), "platform": std::env::consts::OS,
    })
}
#[tauri::command]
async fn refresh(e: Held<'_, Engine>) -> Out {
    e.refresh().await;
    Ok(())
}
#[tauri::command]
async fn ask_address(e: Held<'_, Engine>, address: String) -> Out<Value> {
    let ip = address.trim().parse().map_err(|_| "this is not an IP address")?;
    say(e.ask_address(ip).await).map(|d| json!(d))
}
#[tauri::command]
async fn send_files(e: Held<'_, Engine>, a: Held<'_, App>, to: Vec<String>, paths: Vec<PathBuf>) -> Out {
    for t in to {
        say(e.send_files(id(&t)?, paths.clone()).await)?;
    }
    lock(&a.given).clear();
    Ok(())
}
#[tauri::command]
async fn send_text(e: Held<'_, Engine>, to: Vec<String>, text: String) -> Out {
    for t in to {
        say(e.send_text(id(&t)?, text.clone()))?;
    }
    Ok(())
}
#[tauri::command]
async fn pick(app: AppHandle, folder: bool) -> Vec<PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let d = app.dialog().file();
    let done = move |l: Option<Vec<tauri_plugin_dialog::FilePath>>| {
        let _ = tx.send(l.unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()).collect());
    };
    if folder {
        d.pick_folders(done)
    } else {
        d.pick_files(done)
    }
    rx.await.unwrap_or_default()
}
#[tauri::command]
fn answer(e: Held<'_, Engine>, transfer: String, accept: bool, folder: Option<PathBuf>) -> Out {
    say(e.answer(&transfer, if accept { Answer::Accept { folder } } else { Answer::Decline }))
}
#[tauri::command]
async fn pair(e: Held<'_, Engine>, device: String) -> Out {
    say(e.pair(id(&device)?).await)
}
#[tauri::command]
fn answer_pair(e: Held<'_, Engine>, a: Held<'_, App>, device: String, ok: bool) -> Out {
    lock(&a.pairs).remove(&device);
    e.answer_pair(id(&device)?, ok);
    Ok(())
}
#[tauri::command]
async fn invite(e: Held<'_, Engine>) -> Out<Value> {
    let everywhere = e.reachable().await;
    let code = say(e.invite(true).encode())?;
    let q = qrcode::QrCode::new(code.as_bytes()).map_err(|e| e.to_string())?;
    let svg = q.render::<qrcode::render::svg::Color>().min_dimensions(260, 260).build();
    Ok(json!({ "code": code, "svg": svg, "everywhere": everywhere }))
}
#[tauri::command]
async fn join(e: Held<'_, Engine>, code: String) -> Out {
    say(e.join(&say(Ticket::decode(&code))?).await).map(|_| ())
}
#[derive(Deserialize)]
struct Change {
    auto_accept: Option<bool>,
    favorite: Option<bool>,
    blocked: Option<bool>,
}
#[tauri::command]
fn update_peer(e: Held<'_, Engine>, device: String, change: Change) -> Out {
    e.update_peer(id(&device)?, |p| {
        p.auto_accept = change.auto_accept.unwrap_or(p.auto_accept);
        p.favorite = change.favorite.unwrap_or(p.favorite);
        p.blocked = change.blocked.unwrap_or(p.blocked);
    });
    Ok(())
}
#[tauri::command]
fn forget(e: Held<'_, Engine>, device: String) -> Out {
    e.forget(id(&device)?);
    Ok(())
}
#[tauri::command]
async fn check(e: Held<'_, Engine>, device: String) -> Out<Value> {
    say(e.check(id(&device)?).await).map(|r| json!(r))
}
#[tauri::command]
fn pause(e: Held<'_, Engine>, transfer: String, on: bool) -> Out {
    say(e.pause(&transfer, on))
}
#[tauri::command]
fn cancel(e: Held<'_, Engine>, transfer: String) -> Out {
    say(e.cancel(&transfer))
}
#[tauri::command]
fn first(e: Held<'_, Engine>, transfer: String) {
    e.prioritize(&transfer, 1);
}
#[tauri::command]
async fn set_config(e: Held<'_, Engine>, config: Config) -> Out {
    say(e.set_config(config).await)
}
#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Out {
    let a = app.autolaunch();
    if on { a.enable() } else { a.disable() }.map_err(|e| e.to_string())
}
#[tauri::command]
fn clear_history(e: Held<'_, Engine>) -> Out {
    say(e.clear_history())
}
#[tauri::command]
fn drop_text(a: Held<'_, App>, index: usize) {
    let mut t = lock(&a.texts);
    if index < t.len() {
        t.remove(index);
    }
}
#[tauri::command]
fn drop_given(a: Held<'_, App>) {
    lock(&a.given).clear();
}
/// Opens the folder, never a received file
#[tauri::command]
fn open_folder(app: AppHandle, path: PathBuf) -> Out {
    if !path.is_dir() {
        return Err("the folder is gone".into());
    }
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

// ---- received files
#[tauri::command]
async fn items(e: Held<'_, Engine>) -> Out<Value> {
    let e = e.inner().clone();
    work(move || Ok(json!(e.items()))).await
}
/// Moving to another disk takes its time
async fn work<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Out<T> {
    say(tokio::task::spawn_blocking(f).await.map_err(Into::into).flatten())
}
#[tauri::command]
fn preview(e: Held<'_, Engine>, rules: Vec<Rule>) -> Out<Vec<Move>> {
    say(e.preview(&rules))
}
#[tauri::command]
async fn sort(e: Held<'_, Engine>, ids: Vec<String>) -> Out<Value> {
    let e = e.inner().clone();
    work(move || Ok(e.sort(&ids))).await.map(|(moved, problems)| json!({ "moved": moved, "problems": problems }))
}
#[tauri::command]
async fn move_item(e: Held<'_, Engine>, item: String, folder: PathBuf) -> Out<PathBuf> {
    let e = e.inner().clone();
    work(move || e.move_item(&item, &folder)).await
}
#[tauri::command]
async fn put_back(e: Held<'_, Engine>, item: String) -> Out<PathBuf> {
    let e = e.inner().clone();
    work(move || e.put_back(&item)).await
}
#[tauri::command]
async fn remove_item(e: Held<'_, Engine>, item: String, delete: bool) -> Out {
    let e = e.inner().clone();
    work(move || e.remove_item(&item, delete)).await
}
#[tauri::command]
fn clear_items(e: Held<'_, Engine>) {
    e.clear_items();
}
/// Never something that could run: a click in this window must not start what somebody else sent
#[tauri::command]
fn open_item(app: AppHandle, e: Held<'_, Engine>, item: String) -> Out {
    let i = say(e.item(&item))?;
    if !i.opens() {
        return Err("this kind is not opened from here. Show it in its folder instead".into());
    }
    app.opener().open_path(i.path.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}
#[tauri::command]
fn reveal_item(app: AppHandle, e: Held<'_, Engine>, item: String) -> Out {
    app.opener().reveal_item_in_dir(say(e.item(&item))?.path).map_err(|e| e.to_string())
}

// ---- new versions
/// How this program was installed, and the end of the name of the package that replaces it
fn package() -> Option<(&'static str, &'static str)> {
    use tauri::utils::{config::BundleType, platform::bundle_type};
    if cfg!(not(target_arch = "x86_64")) {
        return None;
    }
    match bundle_type()? {
        BundleType::Nsis => Some(("setup", "windows-x64-setup.exe")),
        BundleType::AppImage => Some(("appimage", "linux-x64.AppImage")),
        BundleType::Deb => Some(("deb", "linux-x64.deb")),
        BundleType::Rpm => Some(("rpm", "linux-x64.rpm")),
        _ => None,
    }
}
#[tauri::command]
async fn check_update(e: Held<'_, Engine>) -> Out {
    say(e.check_update().await)
}
#[tauri::command]
async fn load_update(e: Held<'_, Engine>) -> Out {
    say(e.load_update().await).map(|_| ())
}
#[tauri::command]
fn open_page(app: AppHandle) -> Out {
    app.opener().open_url(update::PAGE, None::<&str>).map_err(|e| e.to_string())
}
/// Only called by the button that says so. The old version stays until the new one is in its place
#[tauri::command]
async fn install_update(app: AppHandle, e: Held<'_, Engine>) -> Out {
    if e.transfers().iter().any(|t| !t.state.over()) {
        return Err("a transfer is running. Install when it has ended".into());
    }
    let new = say(e.ready_update().await)?;
    let done = match package().map(|p| p.0) {
        Some("setup") => std::process::Command::new(&new).args(["/P", "/R", "/UPDATE"]).spawn().map(|_| app.exit(0)).map_err(Into::into),
        Some("appimage") => replace(&new).map(|_| app.restart()),
        // Needs the administrator's password, which only the system may ask for
        Some(_) => app.opener().open_path(new.to_string_lossy(), None::<&str>).map_err(Into::into),
        None => Err(anyhow::anyhow!("there is no package for this kind of installation")),
    };
    done.map_err(|x| {
        e.update_failed(format!("Installing did not work, this version stays: {x:#}"));
        format!("{x:#}")
    })
}
/// Puts the new AppImage where the old one is. The old one stays next to it, in case the new one does not start
fn replace(new: &std::path::Path) -> anyhow::Result<()> {
    let own = PathBuf::from(std::env::var_os("APPIMAGE").ok_or_else(|| anyhow::anyhow!("this is not an AppImage"))?);
    let next = |end: &str| own.with_file_name(format!("{}.{end}", own.file_name().unwrap_or_default().to_string_lossy()));
    let (part, old) = (next("new"), next("old"));
    let r = std::fs::copy(new, &part)
        .and_then(|_| std::fs::set_permissions(&part, std::fs::metadata(&own)?.permissions()))
        .and_then(|_| std::fs::copy(&own, &old))
        .and_then(|_| std::fs::rename(&part, &own));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    Ok(r?)
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}
fn take_args(app: &AppHandle, args: impl Iterator<Item = String>, cwd: &str) {
    let files: Vec<PathBuf> = args.skip(1).filter(|a| !a.starts_with("--")).map(|a| PathBuf::from(cwd).join(a)).filter(|p| p.exists()).collect();
    if !files.is_empty() {
        *lock(&app.state::<App>().given) = files;
        let _ = app.emit("change", ());
    }
}

/// The version that was fetched and waits, once for each
fn ready(e: &Engine, told: &mut String) -> Option<String> {
    let u = e.update();
    let v = u.release.filter(|r| matches!(u.now, update::Step::Ready { .. }) && r.version != *told)?.version;
    told.clone_from(&v);
    Some(v)
}

/// Passes events on to the window, and to the person if the window is not in front
async fn listen(app: AppHandle, e: Engine) {
    let mut ev = e.subscribe();
    let mut told = String::new();
    loop {
        let x = match ev.recv().await {
            Ok(x) => x,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let a = app.state::<App>();
        let note = match &x {
            Event::Offer(v) => Some((format!("{} wants to send {}", v.peer_name, v.title), "Open Aether Share to accept or decline")),
            Event::PairCode { peer, name, code } => {
                lock(&a.pairs).insert(peer.to_string(), json!({ "id": peer, "name": name, "code": code }));
                Some((format!("{name} wants to pair"), "Open Aether Share to compare the code"))
            }
            Event::Paired { peer, .. } => {
                lock(&a.pairs).remove(&peer.to_string());
                None
            }
            Event::Text { name, text, .. } => {
                let mut t = lock(&a.texts);
                t.insert(0, json!({ "name": name, "text": text }));
                t.truncate(20);
                Some((format!("Text from {name}"), "Open Aether Share to read it"))
            }
            Event::Transfer(v) if v.state == State::Done && v.text.is_none() => Some((v.title.clone(), if v.incoming { "Received and verified" } else { "Sent and verified" })),
            Event::Transfer(v) if v.state == State::Failed => Some((v.title.clone(), "The transfer failed")),
            Event::Update => ready(&e, &mut told).map(|v| (format!("Aether Share {v} is ready"), "Open Aether Share to install it")),
            _ => None,
        };
        let _ = app.emit("change", &x);
        let front = app.get_webview_window("main").is_some_and(|w| w.is_focused().unwrap_or(false));
        if let (Some((title, body)), false) = (note, front) {
            let _ = app.notification().builder().title(title).body(body).show();
        }
    }
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let h = app.handle().clone();
    let dir = std::env::var_os("AETHER_SHARE_DATA").map_or_else(store::default_dir, PathBuf::from);
    let engine = tauri::async_runtime::block_on(Engine::start(&dir, None))?;
    engine.set_source(update::Source { package: package().map(|p| p.1.into()), watch: true, ..Default::default() });
    app.manage(engine.clone());
    app.manage(App::default());
    let cwd = std::env::current_dir().unwrap_or_default();
    take_args(&h, std::env::args(), &cwd.to_string_lossy());
    tauri::async_runtime::spawn(listen(h.clone(), engine));
    let open = MenuItem::with_id(app, "open", "Open Aether Share", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("Aether Share").on_menu_event(|app, e| match e.id.as_ref() {
        "open" => show(app),
        "quit" => app.exit(0),
        _ => {}
    });
    if let Some(i) = app.default_window_icon() {
        tray = tray.icon(i.clone());
    }
    if let Err(e) = tray.build(app) {
        eprintln!("no tray icon: {e}"); // not every desktop has one
    }
    if !std::env::args().any(|a| a == "--hidden") {
        show(&h);
    }
    Ok(())
}

fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("AETHER_SHARE_LOG").unwrap_or_else(|_| "error".into());
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            take_args(app, args.into_iter(), &cwd);
            show(app);
        }))
        .plugin(tauri_plugin_autostart::Builder::new().args(["--hidden"]).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            state,
            refresh,
            ask_address,
            send_files,
            send_text,
            pick,
            answer,
            pair,
            answer_pair,
            invite,
            join,
            update_peer,
            forget,
            check,
            pause,
            cancel,
            first,
            set_config,
            set_autostart,
            clear_history,
            drop_text,
            drop_given,
            open_folder,
            items,
            preview,
            sort,
            move_item,
            put_back,
            remove_item,
            clear_items,
            open_item,
            reveal_item,
            check_update,
            load_update,
            install_update,
            open_page
        ])
        .setup(setup)
        .on_window_event(|w, e| match e {
            // Closing ends the program, unless something is still on its way: then it only gets out of the way
            WindowEvent::CloseRequested { api, .. } => {
                let busy = w.app_handle().try_state::<Engine>().is_some_and(|e| e.transfers().iter().any(|t| !t.state.over()));
                if busy {
                    api.prevent_close();
                    let _ = w.minimize();
                    let _ = w.app_handle().notification().builder().title("Aether Share").body("Still transferring. Cancel the transfer, or quit from the tray icon, to end it.").show();
                }
            }
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                *lock(&w.app_handle().state::<App>().given) = paths.clone();
                let _ = w.emit("change", ());
            }
            _ => {}
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|app, e| {
            if let RunEvent::Exit = e
                && let Some(e) = app.try_state::<Engine>()
            {
                tauri::async_runtime::block_on(e.shutdown());
            }
        }),
        Err(e) => {
            eprintln!("Aether Share cannot start: {e}");
            std::process::exit(1);
        }
    }
}
