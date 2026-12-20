// SPDX-License-Identifier: MIT OR Apache-2.0
//! FIFO admission before checkout for native writers that already know their
//! contention key. Database locks and whole-unit retries still protect other nodes.

use std::sync::{Arc, Mutex, PoisonError};

use rustc_hash::FxHashMap;
use tokio::sync::Mutex as Queue;

pub(super) type Key = (&'static str, i64);

#[derive(Default)]
pub(super) struct Queues(Mutex<FxHashMap<Key, Writers>>);

#[derive(Default)]
struct Writers {
    queue: Arc<Queue<()>>,
    tickets: usize,
}

impl Queues {
    pub(super) fn join(&self, key: Key) -> Ticket<'_> {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let writers = map.entry(key).or_default();
        writers.tickets += 1;
        Ticket {
            queues: self,
            key,
            queue: Arc::clone(&writers.queue),
        }
    }
}

pub(super) struct Ticket<'a> {
    queues: &'a Queues,
    key: Key,
    queue: Arc<Queue<()>>,
}

impl Ticket<'_> {
    pub(super) async fn wait(
        &self,
        limit: std::time::Duration,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>, super::RunFailure> {
        tokio::time::timeout(limit, self.queue.lock())
            .await
            .map_err(|_| {
                let message = format!(
                    "timed out waiting for a writer on {} after {} ms",
                    self.key.0,
                    limit.as_millis()
                );
                super::RunFailure::new(
                    erp_fields::Error::new(erp_fields::ErrorKind::Lock, message),
                    0,
                    false,
                )
            })
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        // Count tickets under the map lock. Concurrent drops still hold their
        // Arc fields until after Drop returns, so strong_count can overcount.
        let mut map = self.queues.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(writers) = map.get_mut(&self.key) {
            writers.tickets -= 1;
            if writers.tickets == 0 {
                map.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_departures_retire_only_the_last_ticket() {
        let queues = Queues::default();
        let key = ("test", 1);
        let first = queues.join(key);
        let others: Vec<_> = (0..8).map(|_| queues.join(key)).collect();
        assert!(Arc::ptr_eq(&first.queue, &others[0].queue));
        drop(first);
        assert!(Arc::ptr_eq(&others[0].queue, &queues.join(key).queue));
        let barrier = std::sync::Barrier::new(others.len());
        std::thread::scope(|scope| {
            for other in others {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    drop(other);
                });
            }
        });
        assert!(
            queues
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );
    }
}
