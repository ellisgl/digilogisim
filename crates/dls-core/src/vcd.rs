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

impl<W: Write> VcdWriter<W> {
    /// Writes the header and the current values of `nets`, and marks those
    /// nets as watched in `sim`.
    pub fn new(mut out: W, sim: &mut Simulator, nets: &[NetId]) -> io::Result<VcdWriter<W>> {
        writeln!(out, "$version digilogisim {} $end", env!("CARGO_PKG_VERSION"))?;
        writeln!(out, "$timescale 1ps $end")?;
        writeln!(out, "$scope module {} $end", vcd_name(sim.name()))?;
        let max_net = nets.iter().map(|n| n.index() + 1).max().unwrap_or(0);
        let mut ids = vec![None; max_net];
        for (i, &net) in nets.iter().enumerate() {
            let id = id_code(i);
            let width = sim.net_width(net);
            let name = vcd_name(sim.net_name(net));
            if width == 1 {
                writeln!(out, "$var wire 1 {id} {name} $end")?;
            } else {
                writeln!(out, "$var wire {width} {id} {name} [{}:0] $end", width - 1)?;
            }
            ids[net.index()] = Some(id);
            sim.watch(net);
        }
        writeln!(out, "$upscope $end")?;
        writeln!(out, "$enddefinitions $end")?;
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
    fn id_codes_are_unique() {
        let codes: std::collections::HashSet<String> = (0..20_000).map(id_code).collect();
        assert_eq!(codes.len(), 20_000);
        assert_eq!(id_code(0), "!");
        assert_eq!(id_code(93), "~");
        assert_eq!(id_code(94), "!!");
    }
}
