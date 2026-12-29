//! What a circuit does most: the parts that are computed together, counted
//! while it runs for a moment, and what usually comes after them. Generated
//! code has the usual sets of them written out as they are, one part after
//! the other, instead of finding out which is next each time.

use std::collections::BTreeSet;

use dls_core::{MS, US};

use super::*;

/// How long the circuit is run for: until so many parts have been computed,
/// or for so long.
const EVALUATIONS: u64 = 2_000_000;
const TIME: Time = 100 * MS;

/// Sets of parts, and how often each came up.
#[derive(Default)]
pub(super) struct Profile {
    /// The parts computed in a step, the sequential ones first.
    pub steps: HashMap<Vec<u32>, u64>,
    /// The sequential parts with something new to drive once the gates are
    /// quiet.
    pub commits: HashMap<Vec<u32>, u64>,
    /// Those of this round, so far.
    pub(super) driving: BTreeSet<u32>,
    /// What each of those was followed by, and how often; and the last.
    next: HashMap<Event, HashMap<Event, u64>>,
    last: Option<Event>,
}

/// Something a circuit does: a step that computes these parts, or once the
/// gates are quiet, the drives of these sequential parts.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Event {
    Step(Vec<u32>),
    Commit(Vec<u32>),
}

impl Event {
    pub fn parts(&self) -> &[u32] {
        match self {
            Event::Step(parts) | Event::Commit(parts) => parts,
        }
    }
}

impl Profile {
    /// Counts `event`.
    pub(super) fn note(&mut self, event: Event) {
        let sets = match event {
            Event::Step(_) => &mut self.steps,
            Event::Commit(_) => &mut self.commits,
        };
        *sets.entry(event.parts().to_vec()).or_default() += 1;
        if let Some(last) = self.last.replace(event.clone()) {
            *self.next.entry(last).or_default().entry(event).or_default() += 1;
        }
    }

    /// What follows `event`, if it is the same thing at least two times
    /// in five.
    pub(super) fn after(&self, event: &Event) -> Option<&Event> {
        let next = self.next.get(event)?;
        // Of two that are as common, the same one every time.
        let (usual, n) = next.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))?;
        (n * 5 >= next.values().sum::<u64>() * 2).then_some(usual)
    }

    /// Runs the circuit laid out in `host`, and gives it back with what it
    /// did. One that does not settle has done what it had until then.
    pub(super) fn of(mut host: Host) -> (Host, Profile) {
        let mut code = Interpreted::new(&host, Timing::Steps);
        code.profile = Some(Profile::default());
        let mut settled = code.start(&mut host);
        while settled.is_ok() && host.evaluations < EVALUATIONS && host.now < TIME {
            let until = host.now + 100 * US;
            settled = code.run(&mut host, Some(until));
        }
        (host, code.profile.take().expect("it was put there"))
    }

    /// The `most` sets that take the most time, with their share of it, if
    /// that is more than a half percent, and as many of them as have `room`
    /// parts between them: a large circuit's sets would make a program that
    /// takes long to build.
    pub(super) fn usual(sets: &HashMap<Vec<u32>, u64>, most: usize, mut room: usize) -> Vec<(&[u32], f64)> {
        let mut usual = by_time(sets.iter().map(|(parts, &n)| (parts.as_slice(), n, parts.len() as u64 + 1)));
        usual.truncate(most);
        usual.retain(|(parts, share)| {
            let fits = *share > 0.005 && parts.len() <= room;
            room -= if fits { parts.len() } else { 0 };
            fits
        });
        usual
    }

    /// What is common in the sets that `usual` leaves out: the values of a
    /// word of up to 64 parts, for the words that `words` splits a set into.
    /// The most frequent `most` of each word, with more than one part, and
    /// as many as have `room` parts between them.
    pub(super) fn usual_words<W: Clone + Ord + std::hash::Hash>(
        sets: &HashMap<Vec<u32>, u64>,
        apart: &[(&[u32], f64)],
        words: impl Fn(&[u32]) -> Vec<(W, u64)>,
        most: usize,
        mut room: usize,
    ) -> HashMap<W, Vec<u64>> {
        let mut counts: HashMap<(W, u64), u64> = HashMap::new();
        for (parts, n) in sets.iter().filter(|(parts, _)| !apart.iter().any(|(a, _)| a == parts)) {
            for word in words(parts) {
                *counts.entry(word).or_default() += n;
            }
        }
        let all: u64 = sets.iter().map(|(parts, n)| n * parts.len() as u64).sum();
        let mut usual: HashMap<W, Vec<u64>> = HashMap::new();
        for (key, _) in by_time(counts.iter().map(|(key, &n)| (key, n, key.1.count_ones() as u64))) {
            let ((word, value), n) = (key.clone(), counts[key]);
            let parts = value.count_ones() as usize;
            let of_word = usual.entry(word).or_default();
            if parts > 1 && parts <= room && of_word.len() < most && n * parts as u64 * 1000 > all {
                of_word.push(value);
                room -= parts;
            }
        }
        usual
    }
}

/// The sets, given with how often each came up and how long one takes, by
/// their share of the time.
fn by_time<S: Ord>(sets: impl Iterator<Item = (S, u64, u64)>) -> Vec<(S, f64)> {
    let mut sets: Vec<(S, f64)> = sets.map(|(s, n, each)| (s, (n * each) as f64)).collect();
    let all: f64 = sets.iter().map(|s| s.1).sum();
    sets.iter_mut().for_each(|s| s.1 /= all);
    sets.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    sets
}
