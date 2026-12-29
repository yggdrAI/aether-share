//! Updates from a server on this computer that behaves, and one that does not
use aether_share_core::update::{Source, Step};
use aether_share_core::*;
use data_encoding::HEXLOWER;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;
const NAME: &str = "aether-share-9.1.0-test.exe";

/// Announces the whole length, but stops half way through what is called "/cut"
fn serve(files: Files) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let lines: Vec<String> = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
            let Some(path) = lines.first().and_then(|l| l.split(' ').nth(1)) else { continue };
            let (code, body) = files.lock().unwrap().get(path).map_or((404, vec![]), |b| (200, b.clone()));
            let send = if path == "/cut" { &body[..body.len() / 2] } else { &body[..] };
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).and_then(|_| s.write_all(send));
        }
    });
    at
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_genuine_version_is_fetched() {
    let dir = tempfile::tempdir().unwrap();
    let c = Config { discovery: false, port: 0, downloads: dir.path().join("in"), ..Config::default() };
    let e = Engine::start(&dir.path().join("data"), Some(c)).await.unwrap();
    let files = Files::default();
    let at = serve(files.clone());
    let put = |p: &str, b: &[u8]| drop(files.lock().unwrap().insert(p.into(), b.to_vec()));
    let release = |tag: &str, package: &str| {
        let f = |name: &str, path: &str, size: usize| serde_json::json!({ "name": name, "browser_download_url": format!("{at}{path}"), "size": size });
        let l = [f(NAME, package, 3_000_000), f("SHA256SUMS", "/sums", 0), f("SHA256SUMS.sig", "/sig", 0)];
        put("/releases/latest", serde_json::json!({ "tag_name": tag, "body": "What is new", "html_url": "https://github.com/x", "assets": l }).to_string().as_bytes());
    };
    let key = iroh::SecretKey::generate();
    e.set_source(Source { api: at.clone(), key: HEXLOWER.encode(key.public().as_bytes()), package: Some("test.exe".into()), version: "0.2.0".into(), watch: false, metered: true });

    // Nothing released, the same, an older one
    assert!(e.check_update().await.is_err() && e.update().checked == 0, "nothing released is not the same as being up to date");
    for v in ["v0.2.0", "v0.1.9"] {
        release(v, "/good");
        e.check_update().await.unwrap();
        assert!(e.update().release.is_none(), "{v}");
    }
    assert!(e.load_update().await.is_err(), "nothing to fetch");

    let package: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    use sha2::Digest;
    let sums = format!("# aether-share 9.1.0\n{}  {NAME}\n", HEXLOWER.encode(&sha2::Sha256::digest(&package)));
    put("/sums", sums.as_bytes());
    put("/good", &package);
    put("/cut", &package);
    put("/changed", &[&package[..2_999_999], b"!"].concat());
    release("v9.1.0", "/good");
    e.check_update().await.unwrap();
    let r = e.update().release.unwrap();
    assert_eq!((r.version.as_str(), r.notes.as_str(), r.size), ("9.1.0", "What is new", Some(3_000_000)));
    assert!(e.ready_update().await.is_err(), "nothing is fetched without being asked");

    let updates = dir.path().join("data/updates");
    let left = || std::fs::read_dir(&updates).map_or(0, |d| d.count());
    let fails = async |what: &str| {
        let why = format!("{:#}", e.load_update().await.expect_err(what));
        assert!(matches!(e.update().now, Step::Failed { .. }) && left() == 0, "{what}");
        why
    };
    put("/sig", &iroh::SecretKey::generate().sign(sums.as_bytes()).to_bytes());
    assert!(fails("somebody else signed").await.contains("signature"));
    put("/sig", &key.sign(sums.as_bytes()).to_bytes());
    for (path, says) in [("/changed", "damaged"), ("/cut", "connection"), ("/gone", "start")] {
        release("v9.1.0", path);
        e.check_update().await.unwrap();
        assert!(fails(path).await.contains(says), "{path}: {:?}", e.update().now);
    }
    // After every failure it can simply be tried again
    release("v9.1.0", "/good");
    e.check_update().await.unwrap();
    let p = e.load_update().await.unwrap();
    assert!(std::fs::read(&p).unwrap() == package && e.ready_update().await.unwrap() == p);
    // Somebody changes the file while it waits: it is fetched anew
    std::fs::write(&p, "bad").unwrap();
    assert!(std::fs::read(e.ready_update().await.unwrap()).unwrap() == package);
    // By itself: only where somebody sees it, not where it costs money, and not if it is switched off
    std::fs::remove_file(&p).unwrap();
    e.check_update().await.unwrap();
    let state = async || {
        e.stay_new().await.unwrap();
        matches!(e.update().now, Step::Ready { .. })
    };
    assert!(!state().await, "nobody would see it");
    e.set_source(Source { watch: true, ..e.source() });
    assert!(!state().await, "it costs money");
    e.set_metered(false);
    e.set_config(Config { auto_update: false, ..e.config() }).await.unwrap();
    assert!(!state().await, "it is switched off");
    e.set_config(Config { auto_update: true, ..e.config() }).await.unwrap();
    assert!(state().await && std::fs::read(&p).unwrap() == package);
    // Once it is installed, what was fetched goes away
    e.set_source(Source { version: "9.1.0".into(), ..e.source() });
    e.check_update().await.unwrap();
    assert!(e.update().release.is_none() && !p.exists());
    e.shutdown().await;
}
