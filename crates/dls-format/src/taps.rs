//! Which way signals go through each bus tap.
//!
//! A bus tap joins a bus to its fields without saying which side drives
//! the other: the parts on the nets decide. A tap whose bus side is
//! driven becomes a split, one whose field side is driven a merge, and
//! either costs nothing to simulate. Only a tap driven from both sides
//! passes signals both ways, as a part of its own.

use std::collections::{BTreeMap, BTreeSet};

use dls_core::PinDir;

use crate::{CircuitFile, PartKind};

/// The way signals go through a bus tap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapFlow {
    /// From the bus to its fields; also a tap with neither side driven.
    Split,
    /// From the fields to the bus.
    Merge,
    /// Both ways: each side is driven by something.
    Both,
}

/// Decides each tap's flow. `driven[n]` is true for a net that a part
/// other than a tap drives; each tap is its bus net and its field nets,
/// `None` where a pin is not wired.
///
/// A side of a tap counts as driven when a driven net can be reached from
/// it through other taps, without going back through the tap itself.
pub fn flows(driven: &[bool], taps: &[(Option<usize>, Vec<Option<usize>>)]) -> Vec<TapFlow> {
    // The taps on each net.
    let mut on: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (t, (bus, fields)) in taps.iter().enumerate() {
        for &n in bus.iter().chain(fields.iter().flatten()) {
            on.entry(n).or_default().push(t);
        }
    }
    // Through a tap, a field leads to the bus and the bus to every field,
    // but never one field to another of the same tap: they are different
    // bits. So the search goes on from a net through any tap but the one
    // it came through, and never through `skip`.
    let reaches_driver = |skip: usize, start: &mut dyn Iterator<Item = usize>| {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<(usize, Option<usize>)> = start.map(|n| (n, None)).collect();
        while let Some((n, via)) = stack.pop() {
            if !seen.insert((n, via)) {
                continue;
            }
            if driven.get(n).copied().unwrap_or(false) {
                return true;
            }
            for &t in on.get(&n).into_iter().flatten() {
                if t == skip || Some(t) == via {
                    continue;
                }
                let (bus, fields) = &taps[t];
                if *bus == Some(n) {
                    stack.extend(fields.iter().flatten().map(|&f| (f, Some(t))));
                }
                if fields.contains(&Some(n)) {
                    stack.extend(bus.iter().map(|&b| (b, Some(t))));
                }
            }
        }
        false
    };
    taps.iter()
        .enumerate()
        .map(|(t, (bus, fields))| {
            let bus_driven = reaches_driver(t, &mut bus.iter().copied());
            let fields_driven = reaches_driver(t, &mut fields.iter().flatten().copied());
            match (bus_driven, fields_driven) {
                (true, true) => TapFlow::Both,
                (false, true) => TapFlow::Merge,
                _ => TapFlow::Split,
            }
        })
        .collect()
}

/// The name of a tap's pin for field `i`.
pub fn field_pin(i: usize) -> String {
    format!("f{i}")
}

/// Makes the splitters and mergers of a file from before bus taps into
/// taps, keeping their connections and wires drawn by hand: a split's
/// `in` and a merge's `out` become `bus`, field `k` becomes `fk`. A
/// merger is mirrored, so its bus stays on its right.
pub(crate) fn upgrade_splitters(file: &mut CircuitFile) {
    let mut renamed: BTreeMap<String, (&str, &str)> = BTreeMap::new();
    for (name, part) in &mut file.parts {
        let (fields, bus, field) = match &part.kind {
            PartKind::Split { fields } => (fields.clone(), "in", "out"),
            PartKind::Merge { fields } => (fields.clone(), "out", "in"),
            _ => continue,
        };
        if bus == "out" {
            part.mirror = !part.mirror;
        }
        part.kind = PartKind::Tap { fields };
        part.pins = std::mem::take(&mut part.pins)
            .into_iter()
            .map(|(pin, net)| (tap_pin(&pin, bus, field), net))
            .collect();
        renamed.insert(name.clone(), (bus, field));
    }
    if renamed.is_empty() {
        return;
    }
    file.wires = std::mem::take(&mut file.wires)
        .into_iter()
        .map(|(key, wire)| match key.rsplit_once('.') {
            Some((part, pin)) if renamed.contains_key(part) => {
                let (bus, field) = renamed[part];
                (format!("{part}.{}", tap_pin(pin, bus, field)), wire)
            }
            _ => (key, wire),
        })
        .collect();
}

/// A tap's name for pin `pin` of a splitter whose bus pin is `bus` and
/// whose field pins start with `field`.
fn tap_pin(pin: &str, bus: &str, field: &str) -> String {
    match pin.strip_prefix(field) {
        _ if pin == bus => "bus".into(),
        Some(i) => format!("f{i}"),
        None => pin.into(),
    }
}

impl CircuitFile {
    /// Which way signals go through each of this file's bus taps, by part
    /// name, judged from this file alone: tunnels join their nets, and a
    /// subcircuit's pins drive or read as its ports say.
    pub fn tap_flows(&self) -> BTreeMap<String, TapFlow> {
        // Nets by name, those of tunnels with the same label as one.
        let mut ids: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in self.parts.values() {
            for net in entry.pins.values() {
                let next = ids.len();
                ids.entry(net.as_str()).or_insert(next);
            }
        }
        let mut parent: Vec<usize> = (0..ids.len()).collect();
        fn root(parent: &mut [usize], mut n: usize) -> usize {
            while parent[n] != n {
                parent[n] = parent[parent[n]];
                n = parent[n];
            }
            n
        }
        let mut by_label: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in self.parts.values() {
            if let (PartKind::Tunnel { label, .. }, Some(net)) = (&entry.kind, entry.pins.get("p")) {
                let id = ids[net.as_str()];
                let first = *by_label.entry(label.as_str()).or_insert(id);
                let (a, b) = (root(&mut parent, id), root(&mut parent, first));
                parent[a] = b;
            }
        }
        for id in ids.values_mut() {
            *id = root(&mut parent, *id);
        }
        let mut driven = vec![false; ids.len()];
        let mut names = Vec::new();
        let mut taps = Vec::new();
        for (name, entry) in &self.parts {
            if let PartKind::Tap { fields } = &entry.kind {
                let net = |pin: &str| entry.pins.get(pin).map(|n| ids[n.as_str()]);
                taps.push((net("bus"), (0..fields.len()).map(|i| net(&field_pin(i))).collect()));
                names.push(name.clone());
                continue;
            }
            let Ok(specs) = entry.kind.pin_specs() else { continue };
            for spec in specs.iter().filter(|s| s.dir != PinDir::In) {
                if let Some(net) = entry.pins.get(spec.name.as_ref()) {
                    driven[ids[net.as_str()]] = true;
                }
            }
        }
        names.into_iter().zip(flows(&driven, &taps)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitters_and_mergers_load_as_taps() {
        let text = r#"Circuit(format_version: 3, name: "old", nets: { "bus": 8, "lo": 4, "hi": 4, "b2": 8 },
            parts: {
                "s": (kind: Split(fields: [4, 4]), pins: { "in": "bus", "out0": "lo", "out1": "hi" }),
                "m": (kind: Merge(fields: [4, 4]), pins: { "in0": "lo", "in1": "hi", "out": "b2" }),
            },
            wires: { "s.out1": (via: [(3, 4)]), "m.out": (via: [(5, 6)]) })"#;
        let file = CircuitFile::from_ron(text).unwrap();
        let (s, m) = (&file.parts["s"], &file.parts["m"]);
        assert_eq!((&s.kind, s.mirror), (&PartKind::Tap { fields: vec![4, 4] }, false));
        assert_eq!(
            (&m.kind, m.mirror),
            (&PartKind::Tap { fields: vec![4, 4] }, true),
            "its bus still on the right"
        );
        let pins = |p: &crate::PartEntry| p.pins.iter().map(|(a, b)| format!("{a}={b}")).collect::<Vec<_>>();
        assert_eq!(pins(s), ["bus=bus", "f0=lo", "f1=hi"]);
        assert_eq!(pins(m), ["bus=b2", "f0=lo", "f1=hi"]);
        assert_eq!(file.wires.keys().collect::<Vec<_>>(), ["m.bus", "s.f1"]);
        assert!(file.to_ron().contains(&format!("format_version: {}", crate::FORMAT_VERSION)));
    }

    #[test]
    fn a_tap_follows_whichever_side_is_driven() {
        // Net 0 driven; tap 0 splits it into 1 and 2; tap 1 merges 1 and 3
        // into 4, and net 3 is driven too.
        let driven = [true, false, false, true, false];
        let taps = [(Some(0), vec![Some(1), Some(2)]), (Some(4), vec![Some(1), Some(3)])];
        assert_eq!(flows(&driven, &taps), [TapFlow::Split, TapFlow::Merge]);
    }

    #[test]
    fn a_tap_driven_from_both_sides_goes_both_ways() {
        let taps = [(Some(0), vec![Some(1), None])];
        assert_eq!(flows(&[true, true], &taps), [TapFlow::Both]);
        assert_eq!(flows(&[false, false], &taps), [TapFlow::Split], "undriven: either will do");
    }

    #[test]
    fn a_tap_is_not_driven_through_itself() {
        // Merge, then split again: the split's bus is driven through the
        // merge, but the merge's bus only by the merge.
        let driven = [true, true, false, false, false];
        let taps = [(Some(2), vec![Some(0), Some(1)]), (Some(2), vec![Some(3), Some(4)])];
        assert_eq!(flows(&driven, &taps), [TapFlow::Merge, TapFlow::Split]);
    }
}
