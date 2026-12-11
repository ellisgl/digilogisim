//! The pending-event queue.
//!
//! Events are grouped into one bucket per timestamp. Most events land on a
//! handful of distinct times (the current one, and now plus each part's
//! delay), so pushing an event is usually a hash lookup and an append, and
//! only a new timestamp touches the heap. A whole bucket is taken at once
//! for a delta cycle, in the order its events were pushed.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use crate::time::Time;

/// Hasher for timestamps: one multiply, which spreads the low bits that
/// differ between nearby times.
#[derive(Default)]
pub(crate) struct TimeHasher(u64);

impl Hasher for TimeHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

pub(crate) struct TimeQueue<E> {
    /// Each timestamp that has a bucket, exactly once.
    times: BinaryHeap<Reverse<Time>>,
    buckets: HashMap<Time, Vec<E>, BuildHasherDefault<TimeHasher>>,
    /// Emptied buckets, kept to reuse their allocations.
    spare: Vec<Vec<E>>,
}

impl<E> Default for TimeQueue<E> {
    fn default() -> Self {
        TimeQueue { times: BinaryHeap::new(), buckets: HashMap::default(), spare: Vec::new() }
    }
}

impl<E> TimeQueue<E> {
    pub(crate) fn push(&mut self, time: Time, event: E) {
        if let Some(bucket) = self.buckets.get_mut(&time) {
            bucket.push(event);
            return;
        }
        let mut bucket = self.spare.pop().unwrap_or_default();
        bucket.push(event);
        self.buckets.insert(time, bucket);
        self.times.push(Reverse(time));
    }

    /// The earliest pending time.
    pub(crate) fn peek_time(&self) -> Option<Time> {
        self.times.peek().map(|t| t.0)
    }

    /// Removes and returns every event at the earliest time.
    pub(crate) fn pop_bucket(&mut self) -> Option<(Time, Vec<E>)> {
        let Reverse(time) = self.times.pop()?;
        let bucket = self.buckets.remove(&time).expect("every queued time has a bucket");
        Some((time, bucket))
    }

    /// Gives back a bucket from [`TimeQueue::pop_bucket`] for reuse.
    pub(crate) fn recycle(&mut self, mut bucket: Vec<E>) {
        bucket.clear();
        self.spare.push(bucket);
    }

    /// Every pending event, in no particular order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &E> {
        self.buckets.values().flatten()
    }

    /// The events pending at `time`.
    pub(crate) fn at(&self, time: Time) -> &[E] {
        self.buckets.get(&time).map_or(&[], |b| b.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_come_out_in_time_order_and_keep_push_order() {
        let mut q = TimeQueue::default();
        for (t, e) in [(5, 'a'), (3, 'b'), (5, 'c'), (1, 'd'), (3, 'e')] {
            q.push(t, e);
        }
        let mut out = Vec::new();
        while let Some((t, bucket)) = q.pop_bucket() {
            out.push((t, bucket.iter().collect::<String>()));
            q.recycle(bucket);
        }
        assert_eq!(out, [(1, "d".into()), (3, "be".into()), (5, "ac".into())]);
        q.push(2, 'f');
        assert_eq!(q.peek_time(), Some(2));
        assert_eq!(q.at(2), ['f']);
    }
}
