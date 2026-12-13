//! A model that loads on first use and leaves memory after some idle time.
//! Both AI models live in one: the search model ([`crate::ai`]) and the
//! writing model ([`crate::writer`]).

use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// How often a slot with no idle limit checks whether one was set.
const RECHECK: Duration = Duration::from_secs(60);

pub struct IdleSlot<T> {
    state: Mutex<State<T>>,
    changed: Condvar,
}

struct State<T> {
    value: Option<Arc<T>>,
    last_used: Instant,
}

impl<T: Send + Sync + 'static> IdleSlot<T> {
    /// An empty slot. `idle_limit` is read again on every check (so a
    /// settings change applies without a restart): `None` keeps the value.
    /// `on_unload` runs after the value has been dropped for being idle.
    pub fn new(
        name: &str,
        idle_limit: impl Fn() -> Option<Duration> + Send + 'static,
        on_unload: impl Fn() + Send + 'static,
    ) -> Arc<Self> {
        let slot = Arc::new(Self {
            state: Mutex::new(State {
                value: None,
                last_used: Instant::now(),
            }),
            changed: Condvar::new(),
        });
        let weak = Arc::downgrade(&slot);
        std::thread::Builder::new()
            .name(format!("pithpad-{name}-idle"))
            .spawn(move || watch(&weak, idle_limit, on_unload))
            .expect("spawn idle watcher");
        slot
    }

    /// The value, loading it first if needed. Other callers wait while it
    /// loads, so it is only ever loaded once.
    pub fn get_or_load<E>(&self, load: impl FnOnce() -> Result<T, E>) -> Result<Arc<T>, E> {
        let mut s = self.lock();
        s.last_used = Instant::now();
        if let Some(v) = &s.value {
            return Ok(Arc::clone(v));
        }
        let v = Arc::new(load()?);
        s.value = Some(Arc::clone(&v));
        s.last_used = Instant::now();
        self.changed.notify_all();
        Ok(v)
    }

    /// The value, if loaded, without counting as a use.
    pub fn peek(&self) -> Option<Arc<T>> {
        self.lock().value.clone()
    }

    pub fn is_loaded(&self) -> bool {
        self.lock().value.is_some()
    }

    /// Drops the value now and gives its memory back.
    pub fn clear(&self) {
        let old = self.lock().value.take();
        if old.is_some() {
            drop(old);
            pithpad_ai::release_memory();
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Sleeps until the value has been idle for the limit, then drops it.
/// A value someone still holds (a job in progress) is left alone.
fn watch<T: Send + Sync + 'static>(
    slot: &Weak<IdleSlot<T>>,
    idle_limit: impl Fn() -> Option<Duration>,
    on_unload: impl Fn(),
) {
    loop {
        let Some(slot) = slot.upgrade() else { return };
        let mut s = slot.lock();
        let wait = match (&s.value, idle_limit()) {
            (Some(v), Some(limit)) => {
                let idle = s.last_used.elapsed();
                if idle >= limit && Arc::strong_count(v) == 1 {
                    let old = s.value.take();
                    drop(s);
                    drop(old);
                    pithpad_ai::release_memory();
                    on_unload();
                    continue;
                }
                limit.saturating_sub(idle).max(Duration::from_secs(1))
            }
            (Some(_), None) => RECHECK,
            // Nothing loaded: sleep until something is.
            (None, _) => Duration::from_secs(600),
        };
        let _ = slot.changed.wait_timeout(s, wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn loads_once_and_unloads_when_idle() {
        let unloads = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&unloads);
        let slot = IdleSlot::new(
            "test",
            || Some(Duration::from_millis(200)),
            move || {
                count.fetch_add(1, Ordering::SeqCst);
            },
        );
        let mut loads = 0;
        let a = slot.get_or_load(|| -> Result<u32, ()> {
            loads += 1;
            Ok(7)
        });
        let b = slot.get_or_load(|| -> Result<u32, ()> {
            loads += 1;
            Ok(8)
        });
        assert_eq!((*a.unwrap(), *b.unwrap(), loads), (7, 7, 1));
        // Gone after the idle limit (the watcher wakes at least every second).
        let deadline = Instant::now() + Duration::from_secs(5);
        while slot.is_loaded() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!slot.is_loaded());
        assert_eq!(unloads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_value_in_use_stays() {
        let slot = IdleSlot::new("test", || Some(Duration::ZERO), || {});
        let held = slot.get_or_load(|| -> Result<u32, ()> { Ok(1) }).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        assert!(slot.is_loaded());
        drop(held);
    }

    #[test]
    fn no_limit_keeps_it() {
        let slot = IdleSlot::new("test", || None, || {});
        slot.get_or_load(|| -> Result<u32, ()> { Ok(1) }).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(slot.is_loaded());
        slot.clear();
        assert!(!slot.is_loaded());
    }
}
