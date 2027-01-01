//! Recorded value changes of chosen nets, for the waveform panel.

use std::collections::VecDeque;

use dls_core::vcd::{Recorded, write_recorded};
use dls_core::{NetId, Simulator, Time, Value};
use dls_format::NumberFormat;

/// Changes kept per net; older ones are dropped.
pub const MAX_CHANGES: usize = 100_000;

/// The nets shown in the waveform panel and their history since the
/// simulation (re)started.
#[derive(Default)]
pub struct Waves {
    tracks: Vec<Track>,
}

pub struct Track {
    pub name: String,
    /// The net in the current simulator, if it has one by this name.
    pub id: Option<NetId>,
    /// How its values are written.
    pub format: NumberFormat,
    /// `(time, value)` from the time of each change.
    pub changes: VecDeque<(Time, Value)>,
}

impl Track {
    /// The value at time `t`, if known.
    pub fn value_at(&self, t: Time) -> Option<&Value> {
        let i = self.changes.partition_point(|(ct, _)| *ct <= t);
        i.checked_sub(1).map(|i| &self.changes[i].1)
    }
}

impl Waves {
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn set_format(&mut self, index: usize, format: NumberFormat) {
        self.tracks[index].format = format;
    }

    pub fn contains(&self, name: &str) -> bool {
        self.tracks.iter().any(|t| t.name == name)
    }

    /// Starts showing a net; its history starts with its current value.
    pub fn add(&mut self, name: &str, sim: Option<&mut Simulator>) {
        if self.contains(name) {
            return;
        }
        let mut track =
            Track { name: name.to_string(), id: None, format: NumberFormat::Auto, changes: VecDeque::new() };
        if let Some(sim) = sim {
            bind(&mut track, sim);
        }
        self.tracks.push(track);
    }

    /// Follows a net to its new name.
    pub fn rename(&mut self, old: &str, new: &str) {
        for track in self.tracks.iter_mut().filter(|t| t.name == old) {
            track.name = new.to_string();
        }
    }

    /// What is recorded, up to `now`, as a VCD file; `None` without any.
    /// (Of a net that changed more than [`MAX_CHANGES`] times, the latest.)
    pub fn to_vcd(&self, circuit: &str, now: Time) -> Option<Vec<u8>> {
        let recorded = self.tracks.iter().filter(|t| !t.changes.is_empty()).map(|t| Recorded {
            name: &t.name,
            changes: t.changes.iter().map(|(time, value)| (*time, value)).collect(),
        });
        let recorded: Vec<Recorded<'_>> = recorded.collect();
        let mut out = Vec::new();
        write_recorded(&mut out, circuit, &recorded, now).expect("memory can be written");
        (!recorded.is_empty()).then_some(out)
    }

    pub fn remove(&mut self, index: usize) {
        self.tracks.remove(index);
    }

    /// Clears the history and finds the nets again in a new simulator.
    pub fn rebind(&mut self, sim: &mut Simulator) {
        for track in &mut self.tracks {
            bind(track, sim);
        }
    }

    /// Forgets the changes after `time`, the simulation having gone back
    /// to it.
    pub fn rewind(&mut self, time: Time) {
        for track in &mut self.tracks {
            while track.changes.back().is_some_and(|(t, _)| *t > time) {
                track.changes.pop_back();
            }
        }
    }

    /// Records a change reported by the simulator.
    pub fn record(&mut self, time: Time, net: NetId, value: &Value) {
        for track in self.tracks.iter_mut().filter(|t| t.id == Some(net)) {
            match track.changes.back_mut() {
                // Several delta cycles at one time: keep the last value.
                Some((t, v)) if *t == time => *v = value.clone(),
                _ => {
                    if track.changes.len() == MAX_CHANGES {
                        track.changes.pop_front();
                    }
                    track.changes.push_back((time, value.clone()));
                }
            }
        }
    }
}

fn bind(track: &mut Track, sim: &mut Simulator) {
    track.changes.clear();
    track.id = sim.net(&track.name);
    if let Some(id) = track.id {
        sim.watch(id);
        track.changes.push_back((sim.now(), sim.value(id).clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_changes_of_its_nets() {
        let file = dls_format::CircuitFile::from_ron(
            &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron"))
                .unwrap(),
        )
        .unwrap();
        let mut sim = Simulator::new(file.build().unwrap());
        let mut waves = Waves::default();
        waves.add("count", Some(&mut sim));
        waves.add("count", Some(&mut sim));
        waves.add("nope", Some(&mut sim));
        assert_eq!(waves.tracks().len(), 2);
        assert!(waves.tracks()[1].id.is_none());

        struct Rec<'a>(&'a mut Waves);
        impl dls_core::Observer for Rec<'_> {
            fn net_changed(&mut self, t: Time, n: NetId, v: &Value) {
                self.0.record(t, n, v);
            }
        }
        sim.run_until(5 * dls_core::US, &mut Rec(&mut waves)).unwrap();
        let track = &waves.tracks()[0];
        assert!(track.changes.len() >= 5, "{:?}", track.changes);
        let last = track.changes.back().unwrap();
        assert_eq!(track.value_at(last.0), Some(&last.1));
        assert_eq!(track.value_at(5 * dls_core::US), Some(&last.1));
        assert!(track.changes.iter().zip(track.changes.iter().skip(1)).all(|(a, b)| a.0 < b.0));

        // As a file: the net that exists, and every change of it.
        let vcd = String::from_utf8(waves.to_vcd("counter", sim.now()).unwrap()).unwrap();
        assert!(vcd.contains(" count [") && !vcd.contains("nope"), "{vcd}");
        assert_eq!(vcd.lines().filter(|l| l.starts_with('b')).count(), waves.tracks()[0].changes.len());
        assert!(vcd.ends_with("#5000000\n"), "{vcd}");
        assert!(Waves::default().to_vcd("none", 0).is_none());

        waves.rebind(&mut sim);
        assert_eq!(waves.tracks()[0].changes.len(), 1, "history starts again");
    }
}
