//! The pending-event queue.
//!
//! Events are grouped into one bucket per timestamp. Most events land on a
//! handful of distinct times (the current one, and now plus each part's
//! delay), so the buckets are kept in a ring buffer sorted by time: the
//! next bucket is at the front, new times usually go near the back, and
//! pushing an event is a short binary search and an append. A whole bucket is taken at once for a delta cycle, in the
//! order its events were pushed.

use std::collections::VecDeque;

use crate::time::Time;

pub(crate) struct TimeQueue<E> {
    /// One bucket per pending time, earliest first.
    buckets: VecDeque<(Time, Vec<E>)>,
    /// Emptied buckets, kept to reuse their allocations.
    spare: Vec<Vec<E>>,
}

/// A copy of the pending events, without the spare buckets.
impl<E: Clone> Clone for TimeQueue<E> {
    fn clone(&self) -> Self {
        TimeQueue { buckets: self.buckets.clone(), spare: Vec::new() }
    }
}

impl<E> Default for TimeQueue<E> {
    fn default() -> Self {
        TimeQueue { buckets: VecDeque::new(), spare: Vec::new() }
    }
}

impl<E> TimeQueue<E> {
    pub(crate) fn push(&mut self, time: Time, event: E) {
        // Index of the first bucket not earlier than `time`.
        let i = self.buckets.partition_point(|(t, _)| *t < time);
        if let Some((t, bucket)) = self.buckets.get_mut(i)
            && *t == time
        {
            bucket.push(event);
            return;
        }
        let mut bucket = self.spare.pop().unwrap_or_default();
        bucket.push(event);
        self.buckets.insert(i, (time, bucket));
    }

    /// The earliest pending time.
    pub(crate) fn peek_time(&self) -> Option<Time> {
        self.buckets.front().map(|(t, _)| *t)
    }

    /// Removes and returns every event at the earliest time.
    pub(crate) fn pop_bucket(&mut self) -> Option<(Time, Vec<E>)> {
        self.buckets.pop_front()
    }

    /// Gives back a bucket from [`TimeQueue::pop_bucket`] for reuse.
    #[inline(always)]
    pub(crate) fn recycle(&mut self, mut bucket: Vec<E>) {
        bucket.clear();
        self.spare.push(bucket);
    }

    /// Every pending event, in no particular order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &E> {
        self.buckets.iter().flat_map(|(_, b)| b)
    }

    /// The events pending at `time`.
    pub(crate) fn at(&self, time: Time) -> &[E] {
        let i = self.buckets.partition_point(|(t, _)| *t < time);
        match self.buckets.get(i) {
            Some((t, b)) if *t == time => b,
            _ => &[],
        }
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
