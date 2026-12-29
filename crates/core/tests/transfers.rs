//! Two or more complete engines in one process, talking over real sockets
use aether_share_core::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Dev {
    e: Engine,
    dir: TempDir,
}
fn config(dir: &Path, name: &str) -> Config {
    Config { name: name.into(), downloads: dir.join("in"), discovery: false, port: 0, retry_for: 20, ..Config::default() }
}
async fn dev(name: &str) -> Dev {
    let dir = tempfile::tempdir().unwrap();
    let e = Engine::start(&dir.path().join("data"), Some(config(dir.path(), name))).await.unwrap();
    Dev { e, dir }
}
impl Dev {
    fn inbox(&self) -> PathBuf {
        self.dir.path().join("in")
    }
    fn file(&self, name: &str, size: usize) -> PathBuf {
        let p = self.dir.path().join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, noise(size, name.len() as u64 + size as u64)).unwrap();
        p
    }
}
/// Looks random, is the same every time
fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut v = vec![0; n];
    blake3::Hasher::new().update(&seed.to_le_bytes()).finalize_xof().fill(&mut v);
    v
}
/// Knows and trusts each other; `b` takes everything from `a`
fn friends(a: &Dev, b: &Dev) {
    a.e.learn(b.e.addr());
    b.e.learn(a.e.addr());
    b.e.update_peer(a.e.id(), |p| (p.trusted, p.auto_accept) = (true, true));
}
async fn end(e: &Engine, id: &str) -> View {
    until(e, id, |v| v.state.over()).await
}
async fn until(e: &Engine, id: &str, ok: impl Fn(&View) -> bool) -> View {
    let t = Instant::now();
    loop {
        let v = e.transfers().into_iter().find(|v| v.id == id);
        if let Some(v) = v.clone().filter(&ok) {
            return v;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "took too long: {v:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
fn same(a: &Path, b: &Path) {
    assert!(fs::read(a).unwrap() == fs::read(b).unwrap(), "{} differs from {}", b.display(), a.display());
}
fn listing(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(p).map(|d| d.map(|e| e.unwrap().file_name().into_string().unwrap()).collect()).unwrap_or_default();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn files_arrive_identical() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    let files: Vec<PathBuf> = [("empty", 0), ("one", 1), ("chunk", 1 << 20), ("chunk+1", (1 << 20) + 1), ("big.bin", 30_000_000)].iter().map(|(n, s)| a.file(n, *s)).collect();
    let old = std::time::UNIX_EPOCH + Duration::from_millis(1_234_567_890_123);
    fs::File::options().write(true).open(&files[1]).unwrap().set_modified(old).unwrap();
    let id = a.e.send_files(b.e.id(), files.clone()).await.unwrap();
    let v = end(&a.e, &id).await;
    assert_eq!((v.state, v.files_done, v.bytes_done), (State::Done, 5, v.bytes), "{v:?}");
    assert_eq!(v.route.scope, route::Scope::Local);
    assert_eq!(end(&b.e, &id).await.state, State::Done);
    for f in &files {
        same(f, &b.inbox().join(f.file_name().unwrap()));
    }
    assert_eq!(fs::metadata(b.inbox().join("one")).unwrap().modified().unwrap(), old);
    assert_eq!(listing(&b.inbox()).len(), 5, "nothing is left behind");
    assert_eq!(listing(&b.dir.path().join("data/incoming")).len(), 0);
    assert_eq!((a.e.history().len(), b.e.history().len()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_with_many_files() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    for i in 0..2000 {
        a.file(&format!("tree/{}/{}/f{i}", i % 7, i % 13), i % 3000);
    }
    fs::create_dir_all(a.dir.path().join("tree/empty/inside")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", a.dir.path().join("tree/link")).unwrap();
    let root = a.dir.path().join("tree");
    let id = a.e.send_files(b.e.id(), vec![root.clone()]).await.unwrap();
    let v = end(&a.e, &id).await;
    assert_eq!((v.state, v.files_done), (State::Done, 2000), "{v:?}");
    end(&b.e, &id).await;
    for i in 0..2000 {
        let p = format!("tree/{}/{}/f{i}", i % 7, i % 13);
        same(&a.dir.path().join(&p), &b.inbox().join(&p));
    }
    assert!(b.inbox().join("tree/empty/inside").is_dir());
    assert!(!b.inbox().join("tree/link").exists(), "links are not followed");
    // Once more: the first folder stays as it is
    let id = a.e.send_files(b.e.id(), vec![root]).await.unwrap();
    assert_eq!(end(&a.e, &id).await.state, State::Done);
    end(&b.e, &id).await;
    assert_eq!(listing(&b.inbox()), ["tree", "tree (1)"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn existing_files() {
    for (c, names, first) in [(Conflict::Rename, vec!["x (1).txt", "x.txt"], true), (Conflict::Overwrite, vec!["x (1).txt", "x.txt"], false), (Conflict::Skip, vec!["x.txt"], true)] {
        let (a, b) = (dev("a").await, dev("b").await);
        friends(&a, &b);
        b.e.set_config(Config { conflict: c, ..b.e.config() }).await.unwrap();
        fs::create_dir_all(b.inbox()).unwrap();
        fs::write(b.inbox().join("x.txt"), "mine").unwrap();
        let f = a.file("x.txt", 5000);
        let id = a.e.send_files(b.e.id(), vec![f]).await.unwrap();
        assert_eq!(end(&a.e, &id).await.state, State::Done);
        end(&b.e, &id).await;
        assert_eq!(listing(&b.inbox()), names, "{c:?}");
        assert_eq!(fs::read(b.inbox().join("x.txt")).unwrap() == b"mine", first, "{c:?}");
        assert!(listing(&b.inbox()).iter().any(|n| fs::read(b.inbox().join(n)).unwrap() == b"mine"), "nothing is ever lost");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_receiver_decides() {
    let (a, b) = (dev("a").await, dev("b").await);
    a.e.learn(b.e.addr());
    let f = a.file("x", 100);
    let mut ev = b.e.subscribe();
    let mut offered = async || loop {
        if let Event::Offer(v) = ev.recv().await.unwrap() {
            return v;
        }
    };
    let id = a.e.send_files(b.e.id(), vec![f.clone()]).await.unwrap();
    assert!(a.e.send_files(b.e.id(), vec![f.clone()]).await.is_err(), "the same files twice at once");
    let v = offered().await;
    assert_eq!((v.title.as_str(), v.bytes, v.state), ("x", 100, State::Waiting));
    b.e.answer(&v.id, Answer::Decline).unwrap();
    assert_eq!(end(&a.e, &id).await.state, State::Declined);
    assert!(listing(&b.inbox()).is_empty());

    a.e.send_files(b.e.id(), vec![f.clone()]).await.unwrap();
    let other = b.dir.path().join("elsewhere");
    b.e.answer(&offered().await.id, Answer::Accept { folder: Some(other.clone()) }).unwrap();
    assert_eq!(end(&a.e, &id).await.state, State::Done);
    same(&f, &other.join("x"));

    // Taken back before anybody answered: the question goes away
    let id = a.e.send_files(b.e.id(), vec![f]).await.unwrap();
    let v = offered().await;
    a.e.cancel(&id).unwrap();
    assert_eq!(end(&b.e, &id).await.state, State::Cancelled);
    assert!(b.e.answer(&v.id, Answer::Accept { folder: None }).is_err());

    // Blocked: not even a question
    b.e.update_peer(a.e.id(), |p| p.blocked = true);
    assert!(a.e.check(b.e.id()).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn text_arrives() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    let mut ev = b.e.subscribe();
    let id = a.e.send_text(b.e.id(), "https://example.org/ü".into()).unwrap();
    assert_eq!(end(&a.e, &id).await.state, State::Done);
    loop {
        if let Event::Text { text, .. } = ev.recv().await.unwrap() {
            assert_eq!(text, "https://example.org/ü");
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_resume_cancel() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    a.e.set_config(Config { limit: 20_000_000, ..a.e.config() }).await.unwrap();
    let f = a.file("big", 40_000_000);
    let id = a.e.send_files(b.e.id(), vec![f.clone()]).await.unwrap();
    for e in [&a.e, &b.e] {
        until(&b.e, &id, |v| v.bytes_done > 2_000_000 && v.state == State::Running).await;
        e.pause(&id, true).unwrap();
        until(&a.e, &id, |v| v.state == State::Paused).await;
        until(&b.e, &id, |v| v.state == State::Paused).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let there = b.e.transfers()[0].bytes_done;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(b.e.transfers()[0].bytes_done, there, "nothing moves while paused");
        e.pause(&id, false).unwrap();
    }
    a.e.set_config(Config { limit: 0, ..a.e.config() }).await.unwrap();
    assert_eq!(end(&a.e, &id).await.state, State::Done);
    end(&b.e, &id).await;
    same(&f, &b.inbox().join("big"));

    for who in [&b.e, &a.e] {
        a.e.set_config(Config { limit: 5_000_000, ..a.e.config() }).await.unwrap();
        let id = a.e.send_files(b.e.id(), vec![f.clone()]).await.unwrap();
        until(&b.e, &id, |v| v.bytes_done > 1_000_000 && !v.state.over()).await;
        who.cancel(&id).unwrap();
        assert_eq!(end(&a.e, &id).await.state, State::Cancelled);
        assert_eq!(end(&b.e, &id).await.state, State::Cancelled);
        assert_eq!(listing(&b.inbox()), ["big"], "nothing is left behind");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn goes_on_after_the_receiver_restarts() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    a.e.set_config(Config { limit: 20_000_000, ..a.e.config() }).await.unwrap();
    let files = vec![a.file("big", 40_000_000), a.file("small", 1000)];
    let id = a.e.send_files(b.e.id(), files.clone()).await.unwrap();
    until(&b.e, &id, |v| v.bytes_done > 15_000_000).await;
    let Dev { e, dir } = b;
    e.shutdown().await;
    drop(e);
    until(&a.e, &id, |v| v.state == State::Reconnecting).await;
    // Damage its end, as a power cut would: that part comes again, the rest does not
    let part = walk(&dir.path().join("in")).into_iter().find(|p| p.ends_with("0.part")).unwrap();
    let len = fs::metadata(&part).unwrap().len();
    assert!(len > 10_000_000);
    let f = fs::File::options().write(true).open(&part).unwrap();
    f.set_len(len - 1000).unwrap();
    f.set_len(len).unwrap();
    let t = Instant::now();
    let e = loop {
        match Engine::start(&dir.path().join("data"), Some(config(dir.path(), "b"))).await {
            Ok(e) => break e,
            Err(err) => assert!(t.elapsed() < Duration::from_secs(10), "{err:#}"),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    a.e.learn(e.addr());
    let v = end(&a.e, &id).await;
    assert_eq!(v.state, State::Done, "{v:?}");
    assert!(v.resumed > 8_000_000 && v.resumed < len, "resumed at {} of {len}", v.resumed);
    end(&e, &id).await;
    for f in files {
        same(&f, &dir.path().join("in").join(f.file_name().unwrap()));
    }
    assert_eq!(listing(&dir.path().join("in")), ["big", "small"]);
}
fn walk(p: &Path) -> Vec<PathBuf> {
    fs::read_dir(p)
        .unwrap()
        .flat_map(|e| {
            let p = e.unwrap().path();
            if p.is_dir() { walk(&p) } else { vec![p] }
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn goes_on_after_the_sender_restarts() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    a.e.set_config(Config { limit: 20_000_000, ..a.e.config() }).await.unwrap();
    let f = a.file("big", 40_000_000);
    let id = a.e.send_files(b.e.id(), vec![f.clone()]).await.unwrap();
    until(&b.e, &id, |v| v.bytes_done > 15_000_000).await;
    let Dev { e, dir } = a;
    e.shutdown().await;
    drop(e);
    let e = loop {
        if let Ok(e) = Engine::start(&dir.path().join("data"), Some(config(dir.path(), "a"))).await {
            break e;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    e.learn(b.e.addr());
    assert_eq!(e.send_files(b.e.id(), vec![f.clone()]).await.unwrap(), id, "the same files are the same transfer");
    let v = end(&e, &id).await;
    assert!(v.state == State::Done && v.resumed > 10_000_000, "{v:?}");
    end(&b.e, &id).await;
    same(&f, &b.inbox().join("big"));
}

#[tokio::test(flavor = "multi_thread")]
async fn many_at_once() {
    let (a, b, c, d) = (dev("a").await, dev("b").await, dev("c").await, dev("d").await);
    let to = [&b, &c, &d];
    let f = a.file("shared", 5_000_000);
    let mut ids = vec![];
    for x in to {
        friends(&a, x);
        friends(x, &b);
        ids.push((&a, x, a.e.send_files(x.e.id(), vec![f.clone()]).await.unwrap(), f.clone()));
    }
    for (n, x) in [&c, &d].into_iter().enumerate() {
        // and b receives from several
        let g = x.file(&format!("from{n}"), 3_000_000);
        ids.push((x, &b, x.e.send_files(b.e.id(), vec![g.clone()]).await.unwrap(), g));
    }
    for (from, to, id, f) in ids {
        assert_eq!(end(&from.e, &id).await.state, State::Done);
        end(&to.e, &id).await;
        same(&f, &to.inbox().join(f.file_name().unwrap()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_with_a_code() {
    let (a, b) = (dev("a").await, dev("b").await);
    a.e.learn(b.e.addr());
    for agree in [false, true] {
        let (mut x, mut y) = (a.e.subscribe(), b.e.subscribe());
        let code = async |r: &mut tokio::sync::broadcast::Receiver<Event>| loop {
            if let Event::PairCode { code, .. } = r.recv().await.unwrap() {
                return code;
            }
        };
        let (e, id) = (a.e.clone(), b.e.id());
        let p = tokio::spawn(async move { e.pair(id).await });
        let (m, n) = (code(&mut x).await, code(&mut y).await);
        assert!(m == n && m.len() == 6, "{m} {n}");
        a.e.answer_pair(b.e.id(), true);
        b.e.answer_pair(a.e.id(), agree);
        p.await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        for (e, o) in [(&a.e, &b.e), (&b.e, &a.e)] {
            let p = e.peers().into_iter().find(|p| p.id == o.id());
            assert_eq!(p.as_ref().is_some_and(|p| p.trusted), agree);
            assert!(!p.is_some_and(|p| p.auto_accept), "trust alone does not take files");
        }
    }
    b.e.forget(a.e.id());
    assert!(b.e.peers().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_with_an_invitation() {
    let (a, b, c) = (dev("a").await, dev("b").await, dev("c").await);
    let t = Ticket::decode(&a.e.invite(true).encode().unwrap()).unwrap();
    b.e.join(&t).await.unwrap();
    assert!(a.e.peers()[0].trusted && b.e.peers()[0].trusted);
    assert!(c.e.join(&t).await.is_err(), "it works once");
    assert!(c.e.peers().is_empty() && a.e.peers().len() == 1);
    a.e.update_peer(c.e.id(), |p| p.auto_accept = true);
    assert!(!a.e.peers()[1].auto_accept, "never without pairing");
}

/// As the command line does: it ends as soon as it hears that the pairing worked
#[tokio::test(flavor = "multi_thread")]
async fn pairing_survives_a_program_that_ends_at_once() {
    for _ in 0..5 {
        let (a, b) = (dev("a").await, dev("b").await);
        let t = Ticket::decode(&a.e.invite(true).encode().unwrap()).unwrap();
        let (e, mut ev) = (a.e.clone(), a.e.subscribe());
        let end = tokio::spawn(async move {
            while !matches!(ev.recv().await.unwrap(), Event::Paired { ok: true, .. }) {}
            e.shutdown().await;
        });
        b.e.join(&t).await.unwrap();
        end.await.unwrap();
        assert!(b.e.peers()[0].trusted);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_program_for_each_folder() {
    let a = dev("a").await;
    assert!(Engine::start(&a.dir.path().join("data"), Some(config(a.dir.path(), "a2"))).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_file_is_not_sent() {
    let (a, b) = (dev("a").await, dev("b").await);
    a.e.learn(b.e.addr());
    let f = a.file("x", 1000);
    let mut ev = b.e.subscribe();
    let id = a.e.send_files(b.e.id(), vec![f.clone()]).await.unwrap();
    let v = loop {
        if let Event::Offer(v) = ev.recv().await.unwrap() {
            break v;
        }
    };
    fs::write(&f, "something else").unwrap();
    b.e.answer(&v.id, Answer::Accept { folder: None }).unwrap();
    let v = end(&a.e, &id).await;
    assert!(v.state == State::Failed && v.error.as_ref().unwrap().contains("changed"), "{v:?}");
}

/// A new port, as a stand-in for every setting that needs a new endpoint
#[tokio::test(flavor = "multi_thread")]
async fn settings_change_during_a_transfer() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    let f = a.file("big", 30_000_000);
    a.e.set_config(Config { limit: 10_000_000, ..a.e.config() }).await.unwrap();
    let id = a.e.send_files(b.e.id(), vec![f.clone()]).await.unwrap();
    until(&a.e, &id, |v| v.bytes_done > 8_000_000).await;
    let me = a.e.id();
    a.e.set_config(Config { port: 45799, limit: 0, ..a.e.config() }).await.unwrap();
    assert_eq!(a.e.id(), me);
    let v = end(&a.e, &id).await;
    assert_eq!(v.state, State::Done, "{v:?}");
    assert!(v.resumed > 0, "started again from zero");
    same(&f, &b.inbox().join("big"));
    // The other direction needs the new endpoint to answer
    b.e.learn(a.e.addr());
    b.e.check(me).await.unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn open_files_without_a_path() {
    use std::sync::Arc;
    let (a, b, c) = (dev("a").await, dev("b").await, dev("c").await);
    friends(&a, &b);
    friends(&a, &c);
    let f = a.file("x", 9_000_000);
    let open = Arc::new(fs::File::open(&f).unwrap());
    let kept = a.dir.path().join("kept");
    fs::rename(&f, &kept).unwrap(); // the path is of no use any more
    let p = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let list = vec![(p(&["film.bin"]), Some(open.clone())), (p(&["dir"]), None), (p(&["dir", "again.bin"]), Some(open)), (p(&["dir", "empty"]), None)];
    // Two transfers read the same open file side by side
    let (x, y) = (a.e.send_open(b.e.id(), list.clone()).unwrap(), a.e.send_open(c.e.id(), list).unwrap());
    for (id, d) in [(x, &b), (y, &c)] {
        assert_eq!(end(&a.e, &id).await.state, State::Done);
        same(&kept, &d.inbox().join("film.bin"));
        same(&kept, &d.inbox().join("dir/again.bin"));
        assert!(d.inbox().join("dir/empty").is_dir());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn received_files_are_listed_and_sorted() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    let rule = |name: &str, folder: &str, kinds: Vec<What>| Rule { name: name.into(), on: true, folder: folder.into(), kinds, ..Rule::default() };
    let rules = vec![rule("Pictures", "{type}/{device}", vec![What::Photo]), rule("Trips", "Trips", vec![What::Folder])];
    let (photo, text) = (a.file("sun.jpg", 5000), a.file("notes.txt", 10));
    a.file("trip/day/1.txt", 7);
    a.file("trip/2.txt", 5);
    let send = async |p: Vec<PathBuf>| {
        let id = a.e.send_files(b.e.id(), p).await.unwrap();
        assert_eq!(end(&a.e, &id).await.state, State::Done);
        end(&b.e, &id).await
    };
    // Off: everything stays where it arrived
    send(vec![photo.clone(), text.clone()]).await;
    assert_eq!(listing(&b.inbox()), ["notes.txt", "sun.jpg"]);
    let old = b.e.items();
    assert_eq!((old.len(), old[0].same_as.is_none(), old[0].item.peer_name.as_str()), (2, true, "a"));
    assert_eq!(b.e.preview(&rules).unwrap().len(), 1, "says what it would do");
    assert_eq!(listing(&b.inbox()), ["notes.txt", "sun.jpg"], "and does not do it");
    // On: the next ones are sorted, the same photo is told apart and recognised
    b.e.set_config(Config { organize: Organize { on: true, rules }, ..b.e.config() }).await.unwrap();
    let v = send(vec![a.dir.path().join("trip"), photo.clone()]).await;
    assert_eq!(v.state, State::Done);
    same(&photo, &b.inbox().join("Photos/a/sun.jpg"));
    assert_eq!(fs::read(b.inbox().join("Trips/trip/day/1.txt")).unwrap().len(), 7);
    let l = b.e.items();
    let new = l.iter().find(|i| i.item.category.as_deref() == Some("Pictures")).unwrap();
    assert!(new.same_as.is_some() && !new.missing);
    let trip = l.iter().find(|i| i.item.what == What::Folder).unwrap();
    assert_eq!((trip.item.files, trip.item.bytes), (2, 12));
    // The one from before, by hand; the name is taken there
    let first = l.iter().find(|i| i.item.name == "sun.jpg" && i.item.category.is_none()).unwrap().item.id.clone();
    assert_eq!(b.e.sort(std::slice::from_ref(&first)), (1, vec![]));
    assert_eq!(listing(&b.inbox().join("Photos/a")), ["sun (1).jpg", "sun.jpg"]);
    b.e.put_back(&first).unwrap();
    assert!(b.inbox().join("sun.jpg").exists() && b.e.put_back(&first).is_err());
    b.e.move_item(&first, Path::new("../My stuff")).unwrap();
    assert!(b.inbox().join("_/My stuff/sun.jpg").exists(), "stays inside: {:?}", listing(&b.inbox()));
    b.e.remove_item(&first, true).unwrap();
    assert!(!b.inbox().join("_/My stuff/sun.jpg").exists() && b.e.items().len() == 3);
    // A folder chosen for one transfer is left alone; a rule that cannot work does not harm the transfer
    fs::remove_dir_all(b.inbox().join("Photos")).unwrap();
    fs::write(b.inbox().join("Photos"), "in the way").unwrap();
    send(vec![a.file("moon.jpg", 9)]).await;
    let i = b.e.items().into_iter().next().unwrap();
    assert!(i.item.note.is_some() && i.item.path == b.inbox().join("moon.jpg") && !i.missing, "{i:?}");
}

/// Deleting an old entry must never delete the newer file that has its name now
#[tokio::test(flavor = "multi_thread")]
async fn the_list_follows_names_that_are_used_again() {
    let (a, b) = (dev("a").await, dev("b").await);
    friends(&a, &b);
    b.e.set_config(Config { conflict: Conflict::Overwrite, ..b.e.config() }).await.unwrap();
    let send = async |bytes: usize| {
        let id = a.e.send_files(b.e.id(), vec![a.file("x.txt", bytes)]).await.unwrap();
        assert_eq!(end(&a.e, &id).await.state, State::Done);
        end(&b.e, &id).await;
    };
    let len = |n: &str| fs::metadata(b.inbox().join(n)).map(|m| m.len()).ok();
    send(10).await;
    send(20).await;
    // The first one was renamed to make room, and its entry knows
    let l = b.e.items();
    assert_eq!((l.len(), l[0].item.name.as_str(), l[1].item.name.as_str()), (2, "x.txt", "x (1).txt"));
    b.e.remove_item(&l[1].item.id, true).unwrap();
    assert_eq!((len("x.txt"), len("x (1).txt")), (Some(20), None));
    // Deleted outside of the app, then the name is used again: the old entry does not claim the new file
    fs::remove_file(b.inbox().join("x.txt")).unwrap();
    assert!(b.e.items()[0].missing);
    send(30).await;
    let l = b.e.items();
    assert_eq!((l.len(), l[0].item.bytes, l[0].missing), (1, 30, false));
}
