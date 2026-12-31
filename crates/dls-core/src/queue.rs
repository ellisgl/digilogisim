//! The pending-event queue.
//!
//! Events are grouped into one bucket per timestamp. Most events land on a
//! handful of distinct times (the current one, and now plus each part's
//! delay), so the times are kept in a short sorted list. The next time is
//! at its end, and pushing an event is a short scan from there and an
//! append. A whole bucket is taken at once for a delta cycle, in the order
//! its events were pushed. Its events stay in one of the queue's slots
//! until they are done with: moving the list in and out cost more than
//! reading it.

use crate::time::Time;

/// Up to this many pending times, a scan finds one's place faster than a
/// binary search.
const SCAN: usize = 8;

pub(crate) struct TimeQueue<E> {
    /// The pending times, latest first, so that the next is at the end.
    times: Vec<Time>,
    /// For each of `times`, the slot its events are in.
    order: Vec<u32>,
    /// Lists of events. They stay where they are, and a slot is used again
    /// once its events are done with.
    slots: Vec<Vec<E>>,
    /// Empty slots.
    free: Vec<u32>,
}

impl<E: Clone> Clone for TimeQueue<E> {
    fn clone(&self) -> Self {
        TimeQueue {
            times: self.times.clone(),
            order: self.order.clone(),
            slots: self.slots.clone(),
            free: self.free.clone(),
        }
    }
}

impl<E> Default for TimeQueue<E> {
    fn default() -> Self {
        TimeQueue { times: Vec::new(), order: Vec::new(), slots: Vec::new(), free: Vec::new() }
    }
}

impl<E> TimeQueue<E> {
    /// How many pending times are later than `time`.
    #[inline]
    fn later(&self, time: Time) -> usize {
        if self.times.len() > SCAN {
            return self.times.partition_point(|&t| t > time);
        }
        let mut i = self.times.len();
        while i > 0 && self.times[i - 1] < time {
            i -= 1;
        }
        // `i` is past the times at or after `time`.
        if i > 0 && self.times[i - 1] == time { i - 1 } else { i }
    }

    #[inline(always)]
    pub(crate) fn push(&mut self, time: Time, event: E) {
        let i = self.later(time);
        if self.times.get(i) == Some(&time) {
            self.slots[self.order[i] as usize].push(event);
            return;
        }
        let slot = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Vec::new());
            self.slots.len() as u32 - 1
        });
        self.slots[slot as usize].push(event);
        self.times.insert(i, time);
        self.order.insert(i, slot);
    }

    /// The earliest pending time.
    #[inline]
    pub(crate) fn peek_time(&self) -> Option<Time> {
        self.times.last().copied()
    }

    /// Takes the earliest time off the queue. Its events are in the slot
    /// returned, until [`TimeQueue::free_slot`].
    #[inline]
    pub(crate) fn pop_slot(&mut self) -> Option<(Time, u32)> {
        Some((self.times.pop()?, self.order.pop()?))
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
        self.order.iter().flat_map(|&s| &self.slots[s as usize])
    }

    /// Every pending event with its time, in no particular order.
    pub(crate) fn timed(&self) -> impl Iterator<Item = (Time, &E)> {
        let slots = self.times.iter().zip(&self.order);
        slots.flat_map(|(&time, &s)| self.slots[s as usize].iter().map(move |event| (time, event)))
    }

    /// The events pending at `time`.
    pub(crate) fn at(&self, time: Time) -> &[E] {
        let i = self.later(time);
        if self.times.get(i) == Some(&time) { &self.slots[self.order[i] as usize] } else { &[] }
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

    #[test]
    fn times_stay_in_order_however_many_are_pending() {
        // Past the length where the scan gives way to a binary search.
        let mut q = TimeQueue::default();
        let times: Vec<Time> = (0..40).map(|i| i * 17 % 40).collect();
        for round in 0..2 {
            for &t in &times {
                q.push(t, (t, round));
            }
        }
        for t in 0..40 {
            assert_eq!(q.at(t), [(t, 0), (t, 1)]);
        }
        for t in 0..40 {
            assert_eq!(q.peek_time(), Some(t));
            let (time, slot) = q.pop_slot().unwrap();
            assert_eq!((time, q.slot(slot)), (t, &[(t, 0), (t, 1)][..]));
            q.free_slot(slot);
        }
        assert!(q.pop_slot().is_none());
    }
}
