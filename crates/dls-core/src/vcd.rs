//! Value Change Dump (VCD) output, readable by GTKWave and most waveform
//! viewers.

use std::io::{self, Write};

use crate::circuit::NetId;
use crate::sim::{Observer, Simulator};
use crate::time::Time;
use crate::value::Value;

/// Writes net changes to a VCD file. Use it as the observer of
/// [`Simulator::run_until`].
///
/// The timescale is 1ps, matching simulation time.
pub struct VcdWriter<W: Write> {
    out: W,
    /// Identifier code per net index (`None` = not dumped).
    ids: Vec<Option<String>>,
    last_time: Option<Time>,
    error: Option<io::Error>,
}

/// Identifier codes are short strings of printable ASCII: `!`, `"`, ...
fn id_code(mut n: usize) -> String {
    const FIRST: u8 = b'!';
    const COUNT: usize = (b'~' - b'!' + 1) as usize;
    let mut s = String::new();
    loop {
        s.push((FIRST + (n % COUNT) as u8) as char);
        n /= COUNT;
        if n == 0 {
            return s;
        }
        n -= 1;
    }
}

/// VCD names cannot contain whitespace.
fn vcd_name(name: &str) -> String {
    name.chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect()
}

/// Writes the header: what each of `nets` (its name and width) is called in
/// the file, by the index in its identifier code.
fn write_header<'a>(
    out: &mut impl Write,
    circuit: &str,
    nets: impl Iterator<Item = (&'a str, u32)>,
) -> io::Result<()> {
    writeln!(out, "$version digilogisim {} $end", env!("CARGO_PKG_VERSION"))?;
    writeln!(out, "$timescale 1ps $end")?;
    writeln!(out, "$scope module {} $end", vcd_name(circuit))?;
    for (i, (name, width)) in nets.enumerate() {
        let (id, name) = (id_code(i), vcd_name(name));
        if width == 1 {
            writeln!(out, "$var wire 1 {id} {name} $end")?;
        } else {
            writeln!(out, "$var wire {width} {id} {name} [{}:0] $end", width - 1)?;
        }
    }
    writeln!(out, "$upscope $end")?;
    writeln!(out, "$enddefinitions $end")
}

/// A net's changes, recorded earlier, for [`write_recorded`].
pub struct Recorded<'a> {
    pub name: &'a str,
    /// In order of time; not empty.
    pub changes: Vec<(Time, &'a Value)>,
}

/// Writes changes recorded earlier, up to `end`, as a VCD file. A net whose
/// record starts later than another's is unknown until then.
pub fn write_recorded(
    out: &mut impl Write,
    circuit: &str,
    nets: &[Recorded<'_>],
    end: Time,
) -> io::Result<()> {
    write_header(out, circuit, nets.iter().map(|n| (n.name, n.changes[0].1.width())))?;
    let start = nets.iter().map(|n| n.changes[0].0).min().unwrap_or(end);
    writeln!(out, "#{start}")?;
    writeln!(out, "$dumpvars")?;
    for (i, net) in nets.iter().enumerate() {
        let (time, value) = net.changes[0];
        let unknown = Value::x(value.width());
        write_value(out, &id_code(i), if time == start { value } else { &unknown })?;
    }
    writeln!(out, "$end")?;
    let changes = nets.iter().enumerate().flat_map(|(i, n)| n.changes.iter().map(move |&(t, v)| (t, i, v)));
    let mut changes: Vec<(Time, usize, &Value)> = changes.filter(|&(t, ..)| t > start && t <= end).collect();
    changes.sort_by_key(|&(t, i, _)| (t, i));
    let mut last = start;
    for (time, i, value) in changes {
        if time != last {
            writeln!(out, "#{time}")?;
            last = time;
        }
        write_value(out, &id_code(i), value)?;
    }
    if end > last {
        writeln!(out, "#{end}")?;
    }
    Ok(())
}

impl<W: Write> VcdWriter<W> {
    /// Writes the header and the current values of `nets`, and marks those
    /// nets as watched in `sim`.
    pub fn new(mut out: W, sim: &mut Simulator, nets: &[NetId]) -> io::Result<VcdWriter<W>> {
        write_header(&mut out, sim.name(), nets.iter().map(|&n| (sim.net_name(n), sim.net_width(n))))?;
        let max_net = nets.iter().map(|n| n.index() + 1).max().unwrap_or(0);
        let mut ids = vec![None; max_net];
        for (i, &net) in nets.iter().enumerate() {
            ids[net.index()] = Some(id_code(i));
            sim.watch(net);
        }
        let now = sim.now();
        writeln!(out, "#{now}")?;
        writeln!(out, "$dumpvars")?;
        for &net in nets {
            write_value(&mut out, ids[net.index()].as_deref().unwrap(), sim.value(net))?;
        }
        writeln!(out, "$end")?;
        Ok(VcdWriter { out, ids, last_time: Some(now), error: None })
    }

    /// Writes a final timestamp (so viewers show the full run) and returns
    /// the writer, or the first write error.
    pub fn finish(mut self, end: Time) -> io::Result<W> {
        if let Some(e) = self.error {
            return Err(e);
        }
        if self.last_time.is_none_or(|t| end > t) {
            writeln!(self.out, "#{end}")?;
        }
        self.out.flush()?;
        Ok(self.out)
    }
}

fn write_value(out: &mut impl Write, id: &str, value: &Value) -> io::Result<()> {
    if value.width() == 1 {
        writeln!(out, "{}{id}", value.get(0).to_char().to_ascii_lowercase())
    } else {
        writeln!(out, "b{} {id}", value.to_binary_string())
    }
}

impl<W: Write> Observer for VcdWriter<W> {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        let VcdWriter { out, ids, last_time, error } = self;
        if error.is_some() {
            return;
        }
        let Some(Some(id)) = ids.get(net.index()) else { return };
        let mut write = || {
            if *last_time != Some(time) {
                writeln!(out, "#{time}")?;
                *last_time = Some(time);
            }
            write_value(out, id, value)
        };
        if let Err(e) = write() {
            *error = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_changes_are_merged_by_time() {
        let (zero, one) = (Value::from_u64(1, 0), Value::from_u64(1, 1));
        let (three, z) = (Value::from_u64(4, 3), Value::z(4));
        let nets = [
            Recorded { name: "clk", changes: vec![(0, &zero), (10, &one), (20, &zero), (99, &one)] },
            Recorded { name: "my bus", changes: vec![(10, &three), (15, &z)] },
        ];
        let mut out = Vec::new();
        write_recorded(&mut out, "two nets", &nets, 30).unwrap();
        let text = String::from_utf8(out).unwrap();
        let (header, changes) = text.split_once("$enddefinitions $end\n").unwrap();
        assert!(header.contains("$scope module two_nets $end"), "{header}");
        assert!(header.contains("$var wire 1 ! clk $end\n$var wire 4 \" my_bus [3:0] $end"), "{header}");
        let lines: Vec<&str> = changes.lines().collect();
        assert_eq!(
            lines,
            [
                "#0",
                "$dumpvars",
                "0!",
                "bxxxx \"",
                "$end",
                "#10",
                "1!",
                "b0011 \"",
                "#15",
                "bzzzz \"",
                "#20",
                "0!",
                "#30"
            ]
        );
    }

    #[test]
    fn id_codes_are_unique() {
        let codes: std::collections::HashSet<String> = (0..20_000).map(id_code).collect();
        assert_eq!(codes.len(), 20_000);
        assert_eq!(id_code(0), "!");
        assert_eq!(id_code(93), "~");
        assert_eq!(id_code(94), "!!");
    }
}
