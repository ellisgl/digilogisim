//! What a circuit does most: the parts that are computed together, counted
//! while it runs for a moment. Generated code has the usual sets of them
//! written out as they are, one after the other, instead of finding out
//! which part is next each time.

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
}

impl Profile {
    /// Runs the circuit laid out in `host`, and gives it back with what it
    /// did. One that does not settle has done what it had until then.
    pub(super) fn of(mut host: Host) -> (Host, Profile) {
        let mut code = Interpreted::new(&host);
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
        let weight = |parts: &[u32], n: u64| (n * (parts.len() as u64 + 1)) as f64;
        let all: f64 = sets.iter().map(|(parts, &n)| weight(parts, n)).sum();
        let mut usual: Vec<(&[u32], f64)> =
            sets.iter().map(|(parts, &n)| (parts.as_slice(), weight(parts, n) / all)).collect();
        usual.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        usual.truncate(most);
        usual.retain(|(parts, share)| {
            let fits = *share > 0.005 && parts.len() <= room;
            room -= if fits { parts.len() } else { 0 };
            fits
        });
        usual
    }
}
