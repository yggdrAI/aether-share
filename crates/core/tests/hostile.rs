//! A client that does not play by the rules
use aether_share_core::proto::{self, Hello, Item, Kind, Msg, Offer};
use aether_share_core::*;
use iroh::endpoint::{Connection, RecvStream, SendStream, presets};
use std::fs;
use std::time::Duration;

struct Bad {
    conn: Connection,
    s: SendStream,
    r: RecvStream,
    _e: iroh::Endpoint,
}
async fn victim() -> (Engine, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let c = Config { name: "victim".into(), downloads: dir.path().join("in"), discovery: false, port: 0, ..Config::default() };
    (Engine::start(&dir.path().join("data"), Some(c)).await.unwrap(), dir)
}
impl Bad {
    async fn new(v: &Engine, greet: bool) -> Self {
        let e = iroh::Endpoint::builder(presets::Minimal).relay_mode(iroh::RelayMode::Disabled).bind().await.unwrap();
        let conn = e.connect(v.addr(), proto::ALPN).await.unwrap();
        let (mut s, mut r) = conn.open_bi().await.unwrap();
        if greet {
            proto::send(&mut s, &Msg::Hello(Hello { version: 1, name: "bad\n\u{7}".into(), platform: "x".into() })).await.unwrap();
            proto::recv(&mut r, false).await.unwrap();
            v.update_peer(e.id(), |p| (p.trusted, p.auto_accept) = (true, true));
        }
        Self { conn, s, r, _e: e }
    }
    async fn offer(&mut self, items: Vec<Item>) -> Msg {
        proto::send(&mut self.s, &Msg::Offer(Offer { id: "ab".repeat(16), items, text: None })).await.unwrap();
        self.next().await
    }
    async fn next(&mut self) -> Msg {
        tokio::time::timeout(Duration::from_secs(10), proto::recv(&mut self.r, false)).await.unwrap().unwrap()
    }
    /// A file stream as raw bytes: index, offset, then (length, hash, data)
    async fn stream(&self, index: u32, at: u64, parts: &[(u32, [u8; 32], &[u8])]) {
        let mut u = self.conn.open_uni().await.unwrap();
        let mut b = index.to_be_bytes().to_vec();
        b.extend(at.to_be_bytes());
        for (n, h, d) in parts {
            b.extend(n.to_be_bytes());
            b.extend(h);
            b.extend(*d);
        }
        let _ = u.write_all(&b).await;
        let _ = u.finish();
    }
}
fn item(path: &[&str], size: u64) -> Item {
    Item { path: path.iter().map(|s| s.to_string()).collect(), kind: Kind::File, size, modified: None }
}
fn hash(b: &[u8]) -> [u8; 32] {
    *blake3::hash(b).as_bytes()
}

#[tokio::test(flavor = "multi_thread")]
async fn paths_stay_inside() {
    let (v, dir) = victim().await;
    let mut b = Bad::new(&v, true).await;
    let names: [&[&str]; 6] = [&["..", "..", "evil"], &["../../evil"], &["/etc/evil"], &["a", "..", "..", "..", "evil"], &["C:\\evil"], &[".aether-partial", "evil"]];
    assert!(matches!(b.offer(names.iter().map(|n| item(n, 2)).collect()).await, Msg::Accept { .. }));
    for i in 0..names.len() as u32 {
        b.stream(i, 0, &[(2, hash(b"hi"), b"hi"), (0, hash(b"hi"), b"")]).await;
    }
    while !matches!(b.next().await, Msg::Complete) {}
    fn walk(p: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in fs::read_dir(p).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }
    let mut all = vec![];
    walk(dir.path(), &mut all);
    let evil: Vec<_> = all.iter().filter(|p| p.to_string_lossy().contains("evil")).collect();
    assert_eq!(evil.len(), names.len(), "{all:?}");
    assert!(evil.iter().all(|p| p.starts_with(dir.path().join("in"))), "{evil:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_data_never_appears() {
    let (v, dir) = victim().await;
    let mut b = Bad::new(&v, true).await;
    assert!(matches!(b.offer(vec![item(&["f"], 4)]).await, Msg::Accept { .. }));
    let good = hash(b"good");
    for bad in [&[(4, good, &b"baad"[..])][..], &[(4, good, b"good"), (0, hash(b"x"), b"")], &[(2, hash(b"go"), b"go"), (0, hash(b"go"), b"")]] {
        b.stream(0, 0, bad).await;
        assert!(matches!(b.next().await, Msg::FileRetry { index: 0 }));
        assert!(!dir.path().join("in/f").exists());
    }
    b.stream(0, 0, &[(4, good, b"good"), (0, good, b"")]).await;
    assert!(matches!(b.next().await, Msg::FileDone { index: 0 }));
    assert!(matches!(b.next().await, Msg::Complete));
    assert_eq!(fs::read(dir.path().join("in/f")).unwrap(), b"good");
}

#[tokio::test(flavor = "multi_thread")]
async fn rules_are_enforced() {
    // more than announced; a chunk that is too long; a start that was not agreed on; a file that does not exist
    let h = hash(b"12345678");
    for (index, at, parts) in [(0, 0, vec![(8, h, &b"12345678"[..])]), (0, 0, vec![(u32::MAX, h, b"")]), (0, 2, vec![]), (9, 0, vec![])] {
        let (v, dir) = victim().await;
        let mut b = Bad::new(&v, true).await;
        assert!(matches!(b.offer(vec![item(&["f"], 4)]).await, Msg::Accept { .. }));
        b.stream(index, at, &parts).await;
        assert!(matches!(b.next().await, Msg::Fail { .. }));
        assert!(!dir.path().join("in/f").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_messages_do_no_harm() {
    let (v, dir) = victim().await;
    for bytes in [&b"\xff\xff\xff\xff"[..], b"\0\0\0\x02{}", b"\0\0\0\x04\xff\xfe\0\0", b"GET / HTTP/1.1\r\n\r\n", b""] {
        let mut b = Bad::new(&v, false).await;
        b.s.write_all(bytes).await.unwrap();
        let _ = b.s.finish();
        assert!(tokio::time::timeout(Duration::from_secs(12), proto::recv(&mut b.r, false)).await.unwrap().is_err());
    }
    let mut b = Bad::new(&v, true).await;
    let huge = b.offer(vec![item(&["f"], u64::MAX / 2)]).await;
    assert!(matches!(&huge, Msg::Fail { reason } if reason.contains("space")), "{huge:?}");
    let mut b = Bad::new(&v, true).await;
    assert!(matches!(b.offer(vec![]).await, Msg::Decline { .. }));
    assert!(!dir.path().join("in/f").exists());
    // and it still works for others
    let mut b = Bad::new(&v, true).await;
    assert!(matches!(b.offer(vec![item(&["ok"], 0)]).await, Msg::Accept { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_only_ask() {
    let (v, dir) = victim().await;
    let mut all = vec![];
    for n in 0..5 {
        let mut b = Bad::new(&v, true).await;
        v.forget(b._e.id());
        proto::send(&mut b.s, &Msg::Offer(Offer { id: format!("{n:032}"), items: vec![item(&["f"], 4)], text: None })).await.unwrap();
        b.stream(0, 0, &[(4, hash(b"good"), b"good"), (0, hash(b"good"), b"")]).await; // without waiting
        all.push(b);
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!dir.path().join("in").exists());
    // A secret that was never given out
    let mut b = Bad::new(&v, true).await;
    v.forget(b._e.id());
    proto::send(&mut b.s, &Msg::PairToken { token: [0; 16] }).await.unwrap();
    assert!(matches!(b.next().await, Msg::PairConfirm { ok: false }));
    assert!(v.peers().is_empty());
}
