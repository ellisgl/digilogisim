//! The pending-event queue.
//!
//! Events are grouped into one bucket per timestamp. Most events land on a
//! handful of distinct times (the current one, and now plus each part's
//! delay), so the buckets are kept in a ring buffer sorted by time: the
//! next bucket is at the front, new times usually go near the back, and
//! pushing an event is a short binary search and an append. A whole bucket is
//! taken at once for a delta cycle, in the order its events were pushed. Its
//! events stay in one of the queue's slots until they are done with: moving
//! the list in and out cost more than reading it.

use std::collections::VecDeque;

use crate::time::Time;

pub(crate) struct TimeQueue<E> {
    /// The pending times, earliest first, each with the slot of its bucket.
    buckets: VecDeque<(Time, u32)>,
    /// The buckets' events, which stay where they are. A slot is used again
    /// once its events are done with.
    slots: Vec<Vec<E>>,
    /// Empty slots.
    free: Vec<u32>,
}

impl<E: Clone> Clone for TimeQueue<E> {
    fn clone(&self) -> Self {
        TimeQueue { buckets: self.buckets.clone(), slots: self.slots.clone(), free: self.free.clone() }
    }
}

impl<E> Default for TimeQueue<E> {
    fn default() -> Self {
        TimeQueue { buckets: VecDeque::new(), slots: Vec::new(), free: Vec::new() }
    }
}

impl<E> TimeQueue<E> {
    pub(crate) fn push(&mut self, time: Time, event: E) {
        // Index of the first bucket not earlier than `time`.
        let i = self.buckets.partition_point(|(t, _)| *t < time);
        if let Some(&(t, slot)) = self.buckets.get(i)
            && t == time
        {
            self.slots[slot as usize].push(event);
            return;
        }
        let slot = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Vec::new());
            self.slots.len() as u32 - 1
        });
        self.slots[slot as usize].push(event);
        self.buckets.insert(i, (time, slot));
    }

    /// The earliest pending time.
    pub(crate) fn peek_time(&self) -> Option<Time> {
        self.buckets.front().map(|(t, _)| *t)
    }

    /// Takes the earliest time off the queue. Its events are in the slot
    /// returned until [`TimeQueue::free_slot`].
    #[inline]
    pub(crate) fn pop_slot(&mut self) -> Option<(Time, u32)> {
        self.buckets.pop_front()
    }

    /// The events in a slot from [`TimeQueue::pop_slot`].
    #[inline]
    pub(crate) fn slot(&self, slot: u32) -> &[E] {
        &self.slots[slot as usize]
    }

    /// Gives back a slot from [`TimeQueue::pop_slot`] for reuse.
    #[inline]
    pub(crate) fn free_slot(&mut self, slot: u32) {
        self.slots[slot as usize].clear();
        self.free.push(slot);
    }

    /// Every pending event, in no particular order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &E> {
        self.buckets.iter().flat_map(|&(_, b)| &self.slots[b as usize])
    }

    /// The events pending at `time`.
    pub(crate) fn at(&self, time: Time) -> &[E] {
        let i = self.buckets.partition_point(|(t, _)| *t < time);
        match self.buckets.get(i) {
            Some(&(t, b)) if t == time => &self.slots[b as usize],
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
        while let Some((t, slot)) = q.pop_slot() {
            out.push((t, q.slot(slot).iter().collect::<String>()));
            q.free_slot(slot);
        }
        assert_eq!(out, [(1, "d".into()), (3, "be".into()), (5, "ac".into())]);
        q.push(2, 'f');
        assert_eq!(q.peek_time(), Some(2));
        assert_eq!(q.at(2), ['f']);
    }
}
