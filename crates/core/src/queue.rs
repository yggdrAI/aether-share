//! Which transfer may run next: higher priority first, then whoever asked first
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

#[derive(Default)]
struct Line {
    max: usize,
    used: usize,
    seq: u64,
    waiting: Vec<(i32, u64, String)>,
}
#[derive(Default)]
pub struct Queue {
    line: Mutex<Line>,
    bell: Notify,
}
pub struct Slot(Arc<Queue>);
struct Place<'a>(&'a Queue, u64);

impl Queue {
    pub fn new(max: usize) -> Arc<Self> {
        let q = Self::default();
        q.lock().max = max.max(1);
        Arc::new(q)
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn set_max(&self, max: usize) {
        self.lock().max = max.max(1);
        self.bell.notify_waiters();
    }
    pub fn prioritize(&self, id: &str, priority: i32) {
        self.lock().waiting.iter_mut().filter(|w| w.2 == id).for_each(|w| w.0 = priority);
        self.bell.notify_waiters();
    }
    pub async fn enter(self: &Arc<Self>, id: &str) -> Slot {
        let seq = {
            let mut l = self.lock();
            l.seq += 1;
            let s = l.seq;
            l.waiting.push((0, s, id.into()));
            s
        };
        let _place = Place(self, seq); // leaves the line, also when this is dropped while waiting
        loop {
            let bell = self.bell.notified();
            tokio::pin!(bell);
            bell.as_mut().enable();
            {
                let mut l = self.lock();
                let first = l.waiting.iter().max_by_key(|w| (w.0, std::cmp::Reverse(w.1))).map(|w| w.1);
                if l.used < l.max && first == Some(seq) {
                    l.used += 1;
                    return Slot(self.clone());
                }
            }
            bell.await;
        }
    }
}
impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.lock().waiting.retain(|w| w.1 != self.1);
        self.0.bell.notify_waiters();
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.lock().used -= 1;
        self.0.bell.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[tokio::test]
    async fn order_and_priority() {
        let q = Queue::new(1);
        let first = q.enter("a").await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        for id in ["b", "c", "d"] {
            let (q, tx) = (q.clone(), tx.clone());
            tokio::spawn(async move {
                let _s = q.enter(id).await;
                tx.send(id).unwrap();
            });
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        q.prioritize("d", 5);
        assert!(rx.try_recv().is_err());
        drop(first);
        assert_eq!([rx.recv().await, rx.recv().await, rx.recv().await], [Some("d"), Some("b"), Some("c")]);
    }
}
