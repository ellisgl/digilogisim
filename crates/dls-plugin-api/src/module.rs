//! A plugin compiled to a WASM module, and the program that loads it
//! (`dls-plugin-host`): what passes between them.
//!
//! A plugin crate becomes a module when it is built for
//! `wasm32-unknown-unknown` as a `cdylib` with its `wasm` feature: then
//! [`plugin!`](crate::plugin) also writes the module's exports, which run
//! the crate's chips in the module, each in a
//! [`PartHost`](dls_core::sim::host::PartHost). The program reads the
//! chips the module has, builds parts by number and evaluates them,
//! passing their inputs in and their drives and wake-ups out.
//!
//! Every export takes and gives 32-bit integers. A request goes in a
//! buffer the module keeps (`dls_buffer(len)` gives its address, which
//! stays the same until a longer one is asked for); an answer is a frame
//! in the module's memory, whose address the export returns: its length
//! (`u32`, counting what follows), a status byte ([`OK`] or [`ERR`]), and
//! the answer, or the error's text. Numbers are little-endian, text is
//! its length (`u32`) and UTF-8, and a value of a pin of `w` bits is its
//! two planes (see [`Value`]), `ceil(w / 64)` words of each.
//!
//! | export | request | answer |
//! |---|---|---|
//! | `dls_abi_version() -> u32` | | [`ABI_VERSION`] |
//! | `dls_buffer(len) -> ptr` | | the request buffer |
//! | `dls_plugin() -> frame` | | package, version; chips: name, category, description; parameters: name, default, description, choices |
//! | `dls_build(chip) -> frame` | parameters: name, value | handle, type name, pins (name, width, [`PinDir`], [`Strength`], sampled), delay (rise, fall, [`DelayMode`]), [`SEQUENTIAL`] \| [`TIMELESS`] \| [`CLOCK`], [`PICTURE`] \| [`KEYS`] |
//! | `dls_eval(handle) -> frame` | [`INIT`] \| [`WAKEUP`], time, the input pins' values, each pass pin's followed by what the rest of its net drives, strong and weak; for a part with [`KEYS`], the keys typed since: their number (`u32`) and codes | drives (pin, [`DELAY`] \| [`PASS`], the delay if it has one, value, and a pass pin's weak value), wake-up times |
//! | `dls_picture(handle) -> frame` | whether the program has a picture of the part (`u8`), and its number | [`SAME`], or [`NONE`], or [`NEW`] and the picture: width, height (`u32`), number (`u64`), aspect (the bits of an `f32`), the pixels' number and the pixels (`u32`) |
//! | `dls_snapshot(handle) -> frame` | | a handle to a copy of the part |
//! | `dls_drop(handle)` | | |
//! | `dls_panic() -> frame` | | what the last panic said |

use std::cell::RefCell;
use std::collections::BTreeMap;

use dls_core::sim::host::PartHost;
use dls_core::{Component, DelayMode, PinDir, PinSpec, Strength, Time, Value};
use dls_parts::library::Plugin;

/// The version of this interface: a program loads only modules of its
/// own version.
pub const ABI_VERSION: u32 = 2;

/// Status byte of an answer that went well.
pub const OK: u8 = 0;
/// Status byte of an error: the text follows.
pub const ERR: u8 = 1;

/// Request flag: initialize the part ([`Component::init`]).
pub const INIT: u8 = 1;
/// Request flag: a wake-up the part asked for.
pub const WAKEUP: u8 = 2;

/// Drive flag: the drive has a delay of its own, which follows; without
/// it, the part's delay.
pub const DELAY: u8 = 1;
/// Drive flag: a pass pin driven strong and weak
/// ([`dls_core::EvalContext::drive_pass`]): two values follow.
pub const PASS: u8 = 2;

/// Part flag: [`Component::is_sequential`].
pub const SEQUENTIAL: u8 = 1;
/// Part flag: [`Component::is_timeless`].
pub const TIMELESS: u8 = 2;
/// Part flag: [`Component::is_clock_source`].
pub const CLOCK: u8 = 4;

pub fn put_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}

pub fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// A value, without its width: the reader knows it from the pin.
pub fn put_value(out: &mut Vec<u8>, v: &Value) {
    for &w in v.val_words().iter().chain(v.mask_words()) {
        put_u64(out, w);
    }
}

pub fn pin_dir_code(dir: PinDir) -> u8 {
    match dir {
        PinDir::In => 0,
        PinDir::Out => 1,
        PinDir::InOut => 2,
        PinDir::Pass => 3,
    }
}

pub fn pin_dir(code: u8) -> Result<PinDir, String> {
    Ok(match code {
        0 => PinDir::In,
        1 => PinDir::Out,
        2 => PinDir::InOut,
        3 => PinDir::Pass,
        _ => return Err(format!("no pin direction {code}")),
    })
}

/// Device flag: the part shows a picture ([`dls_core::Device::picture`]).
pub const PICTURE: u8 = 1;
/// Device flag: the part takes typed keys
/// ([`dls_core::Device::takes_keys`]).
pub const KEYS: u8 = 2;

/// Picture answer: the picture is the one the program has.
pub const SAME: u8 = 0;
/// Picture answer: the picture follows.
pub const NEW: u8 = 1;
/// Picture answer: the part shows no picture now.
pub const NONE: u8 = 2;

/// Reads what [`put_u8`] and the others wrote.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end =
            self.at.checked_add(n).filter(|&e| e <= self.data.len()).ok_or("the message is cut short")?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    pub fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    pub fn str(&mut self) -> Result<&'a str, String> {
        let len = self.u32()? as usize;
        std::str::from_utf8(self.take(len)?).map_err(|_| "text that is not UTF-8".to_string())
    }

    /// A value of `width` bits.
    pub fn value(&mut self, width: u32) -> Result<Value, String> {
        if width == 0 {
            return Err("a value of no bits".into());
        }
        let words = width.div_ceil(64) as usize;
        let mut planes = Vec::with_capacity(2 * words);
        for _ in 0..2 * words {
            planes.push(self.u64()?);
        }
        Ok(Value::from_plane_words(width, &planes[..words], &planes[words..]))
    }

    /// A count of items still to read, each at least `least` bytes: a
    /// count the message cannot hold is an error, not an allocation.
    pub fn count(&mut self, least: usize) -> Result<usize, String> {
        let n = self.u32()? as usize;
        if n.saturating_mul(least) > self.data.len() - self.at {
            return Err("the message is cut short".into());
        }
        Ok(n)
    }
}

/// A part built in the module.
struct Part {
    component: Box<dyn Component>,
    pins: Vec<PinSpec>,
    host: PartHost,
    /// [`PICTURE`] | [`KEYS`]: what the part has as a device.
    device: u8,
}

impl Part {
    fn new(mut component: Box<dyn Component>) -> Part {
        let pins = component.pins();
        let host = PartHost::new(&pins);
        let device = component.device().map_or(0, |d| {
            let keys = if d.takes_keys() { KEYS } else { 0 };
            keys | if d.picture().is_some() { PICTURE } else { 0 }
        });
        Part { component, pins, host, device }
    }
}

/// The module's side: a plugin's chips, and the parts built from them.
pub struct Guest {
    plugin: &'static Plugin,
    parts: Vec<Option<Part>>,
}

impl Guest {
    pub fn new(plugin: &'static Plugin) -> Guest {
        Guest { plugin, parts: Vec::new() }
    }

    /// The answer to `dls_plugin`.
    pub fn describe(&self, out: &mut Vec<u8>) {
        put_str(out, self.plugin.package);
        put_str(out, self.plugin.version);
        put_u32(out, self.plugin.chips.len() as u32);
        for chip in self.plugin.chips {
            put_str(out, chip.name);
            put_str(out, chip.category);
            put_str(out, chip.description);
            put_u32(out, chip.params.len() as u32);
            for p in chip.params {
                put_str(out, p.name);
                put_str(out, p.default);
                put_str(out, p.description);
                put_u32(out, p.choices.len() as u32);
                for c in p.choices {
                    put_str(out, c);
                }
            }
        }
    }

    /// Builds chip number `chip` with the parameters in `request`, for
    /// `dls_build`.
    pub fn build(&mut self, chip: u32, request: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
        let info = self.plugin.chips.get(chip as usize).ok_or_else(|| format!("no chip number {chip}"))?;
        let mut r = Reader::new(request);
        let mut params = BTreeMap::new();
        for _ in 0..r.count(8)? {
            params.insert(r.str()?.to_string(), r.str()?.to_string());
        }
        let part = Part::new(info.build(&params)?);
        let c = &part.component;
        let delay = c.default_delay();
        put_u32(out, self.add(part));
        let part = self.parts.last().unwrap().as_ref().unwrap();
        put_str(out, part.component.type_name());
        put_u32(out, part.pins.len() as u32);
        for pin in &part.pins {
            put_str(out, &pin.name);
            put_u32(out, pin.width);
            put_u8(out, pin_dir_code(pin.dir));
            put_u8(out, matches!(pin.strength, Strength::Weak) as u8);
            put_u8(out, pin.sampled as u8);
        }
        put_u64(out, delay.rise);
        put_u64(out, delay.fall);
        put_u8(out, matches!(delay.mode, DelayMode::Transport) as u8);
        let c = &part.component;
        put_u8(
            out,
            if c.is_sequential() { SEQUENTIAL } else { 0 }
                | if c.is_timeless() { TIMELESS } else { 0 }
                | if c.is_clock_source() { CLOCK } else { 0 },
        );
        put_u8(out, part.device);
        Ok(())
    }

    /// Stores `part`, at the end, and gives its handle.
    fn add(&mut self, part: Part) -> u32 {
        self.parts.push(Some(part));
        self.parts.len() as u32 - 1
    }

    fn part(&mut self, handle: u32) -> Result<&mut Part, String> {
        self.parts
            .get_mut(handle as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| format!("no part {handle}"))
    }

    /// Evaluates part `handle` as `request` says, for `dls_eval`.
    pub fn eval(&mut self, handle: u32, request: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
        let part = self.part(handle)?;
        let mut r = Reader::new(request);
        let flags = r.u8()?;
        let now: Time = r.u64()?;
        for (i, pin) in part.pins.iter().enumerate() {
            if pin.is_input() {
                part.host.set_input(i, r.value(pin.width)?);
            }
            if pin.dir == PinDir::Pass {
                let (strong, weak) = (r.value(pin.width)?, r.value(pin.width)?);
                part.host.set_others(i, strong, weak);
            }
        }
        if part.device & KEYS != 0 {
            let keys = r.count(1)?;
            if let Some(device) = part.component.device() {
                for _ in 0..keys {
                    device.key(r.u8()?);
                }
            }
        }
        if flags & WAKEUP != 0 {
            part.host.set_wakeup();
        }
        let drives = part.host.evaluate(part.component.as_mut(), now, flags & INIT != 0).to_vec();
        let (delays, weak) = (part.host.delays(), part.host.weak());
        // A pass pin's weak drive goes with the strong one before it.
        let paired = |i: usize| weak.get(i + 1) == Some(&true) && !weak[i] && drives[i + 1].0 == drives[i].0;
        let count = out.len();
        put_u32(out, 0);
        let mut written = 0u32;
        let mut i = 0;
        while i < drives.len() {
            let (pin, value) = &drives[i];
            put_u32(out, *pin);
            put_u8(out, if delays[i].is_some() { DELAY } else { 0 } | if paired(i) { PASS } else { 0 });
            if let Some(d) = delays[i] {
                put_u64(out, d);
            }
            put_value(out, value);
            if paired(i) {
                put_value(out, &drives[i + 1].1);
                i += 1;
            }
            written += 1;
            i += 1;
        }
        out[count..count + 4].copy_from_slice(&written.to_le_bytes());
        let wakes = part.host.wakes();
        put_u32(out, wakes.len() as u32);
        for t in wakes {
            put_u64(out, t);
        }
        Ok(())
    }

    /// The picture part `handle` shows, if it is not the one `request`
    /// says the program has, for `dls_picture`.
    pub fn picture(&mut self, handle: u32, request: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
        let part = self.part(handle)?;
        let mut r = Reader::new(request);
        let has = (r.u8()? != 0).then_some(r.u64()?);
        match part.component.device().and_then(|d| d.picture()) {
            None => put_u8(out, NONE),
            // A picture still being drawn has no number of its own.
            Some(p) if has == Some(p.frames) && p.frames != u64::MAX => put_u8(out, SAME),
            Some(p) => {
                put_u8(out, NEW);
                put_u32(out, p.width as u32);
                put_u32(out, p.height as u32);
                put_u64(out, p.frames);
                put_u32(out, p.aspect.to_bits());
                put_u32(out, p.pixels.len() as u32);
                out.reserve(4 * p.pixels.len());
                for &pixel in p.pixels {
                    put_u32(out, pixel);
                }
            }
        }
        Ok(())
    }

    /// Copies part `handle`, for `dls_snapshot`.
    pub fn snapshot(&mut self, handle: u32) -> Result<u32, String> {
        let part = self.part(handle)?;
        let copy = part
            .component
            .snapshot()
            .ok_or_else(|| format!("a {} cannot be copied", part.component.type_name()))?;
        let copy = Part::new(copy);
        // Reuse a free handle.
        match self.parts.iter().position(Option::is_none) {
            Some(free) => {
                self.parts[free] = Some(copy);
                Ok(free as u32)
            }
            None => Ok(self.add(copy)),
        }
    }

    /// Drops part `handle`, for `dls_drop`.
    pub fn drop_part(&mut self, handle: u32) {
        if let Some(slot) = self.parts.get_mut(handle as usize) {
            *slot = None;
        }
    }
}

/// The module's exports, which [`plugin!`](crate::plugin) writes as
/// `extern "C"` functions. Not for use otherwise.
#[doc(hidden)]
pub mod exports {
    use super::*;

    thread_local! {
        static GUEST: RefCell<Option<Guest>> = const { RefCell::new(None) };
        static REQUEST: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static PANIC: RefCell<String> = const { RefCell::new(String::new()) };
    }

    /// Writes an answer frame and gives its address.
    fn answer(f: impl FnOnce(&mut Vec<u8>) -> Result<(), String>) -> u32 {
        ANSWER.with_borrow_mut(|out| {
            out.clear();
            out.extend_from_slice(&[0; 4]);
            out.push(OK);
            if let Err(e) = f(out) {
                out.truncate(4);
                out.push(ERR);
                out.extend_from_slice(e.as_bytes());
            }
            let len = (out.len() - 4) as u32;
            out[..4].copy_from_slice(&len.to_le_bytes());
            out.as_ptr() as usize as u32
        })
    }

    fn with_guest(f: impl FnOnce(&mut Guest, &[u8], &mut Vec<u8>) -> Result<(), String>) -> u32 {
        answer(|out| {
            GUEST.with_borrow_mut(|guest| {
                let guest = guest.as_mut().ok_or("dls_plugin was not called first")?;
                REQUEST.with_borrow(|request| f(guest, request, out))
            })
        })
    }

    pub fn buffer(len: u32) -> u32 {
        REQUEST.with_borrow_mut(|request| {
            if request.len() < len as usize {
                request.resize(len as usize, 0);
            }
            request.as_ptr() as usize as u32
        })
    }

    pub fn plugin(plugin: &'static Plugin) -> u32 {
        std::panic::set_hook(Box::new(|info| PANIC.with_borrow_mut(|p| *p = info.to_string())));
        let guest = Guest::new(plugin);
        let at = answer(|out| {
            guest.describe(out);
            Ok(())
        });
        GUEST.with_borrow_mut(|g| *g = Some(guest));
        at
    }

    pub fn build(chip: u32) -> u32 {
        with_guest(|g, request, out| g.build(chip, request, out))
    }

    pub fn eval(handle: u32) -> u32 {
        with_guest(|g, request, out| g.eval(handle, request, out))
    }

    pub fn picture(handle: u32) -> u32 {
        with_guest(|g, request, out| g.picture(handle, request, out))
    }

    pub fn snapshot(handle: u32) -> u32 {
        with_guest(|g, _, out| {
            put_u32(out, g.snapshot(handle)?);
            Ok(())
        })
    }

    pub fn drop_part(handle: u32) {
        GUEST.with_borrow_mut(|g| {
            if let Some(g) = g {
                g.drop_part(handle);
            }
        });
    }

    pub fn panic_message() -> u32 {
        let message = PANIC.with_borrow(String::clone);
        answer(|out| {
            out.extend_from_slice(message.as_bytes());
            Ok(())
        })
    }
}

/// The exports of a plugin's module, for [`plugin!`](crate::plugin).
#[doc(hidden)]
#[macro_export]
macro_rules! __module_exports {
    ($plugin:path) => {
        // A crate built only as a library need not have a `wasm` feature.
        #[allow(unexpected_cfgs)]
        const _: () = {
            #[cfg(all(target_arch = "wasm32", feature = "wasm"))]
            const _: () = {
                use $crate::module::exports as e;
                #[unsafe(no_mangle)]
                extern "C" fn dls_abi_version() -> u32 {
                    $crate::module::ABI_VERSION
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_buffer(len: u32) -> u32 {
                    e::buffer(len)
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_plugin() -> u32 {
                    e::plugin(&$plugin)
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_build(chip: u32) -> u32 {
                    e::build(chip)
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_eval(handle: u32) -> u32 {
                    e::eval(handle)
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_picture(handle: u32) -> u32 {
                    e::picture(handle)
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_snapshot(handle: u32) -> u32 {
                    e::snapshot(handle)
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_drop(handle: u32) {
                    e::drop_part(handle)
                }
                #[unsafe(no_mangle)]
                extern "C" fn dls_panic() -> u32 {
                    e::panic_message()
                }
            };
        };
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use dls_core::{EvalContext, Logic};
    use dls_parts::library::{ChipInfo, ChipParams, ParamInfo};

    /// Counts rising edges of `clk` on `q`, `width` bits wide; drives
    /// `q` after 3, and asks to be woken 10 after each edge.
    #[derive(Clone)]
    struct Counter {
        width: u32,
        count: u64,
        clk: Logic,
    }

    impl Component for Counter {
        dls_core::snapshot_by_clone!();
        fn type_name(&self) -> &'static str {
            "counter"
        }
        fn pins(&self) -> Vec<PinSpec> {
            vec![PinSpec::input("clk", 1), PinSpec::output("q", self.width)]
        }
        fn init(&mut self, ctx: &mut EvalContext<'_>) {
            self.clk = ctx.input(0).get(0);
            ctx.drive(1, Value::from_u64(self.width, 0));
        }
        fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
            let clk = ctx.input(0).get(0);
            if self.clk == Logic::Zero && clk == Logic::One {
                self.count += 1;
                ctx.drive_after(1, Value::from_u64(self.width, self.count), 3);
                ctx.wake_after(10);
            }
            self.clk = clk;
        }
        fn is_sequential(&self) -> bool {
            true
        }
    }

    fn counter(p: &ChipParams) -> Result<Box<dyn Component>, String> {
        Ok(Box::new(Counter { width: p.number("width")? as u32, count: 0, clk: Logic::X }))
    }

    static PLUGIN: Plugin = Plugin {
        package: "counters",
        krate: "counters",
        version: "1.2.3",
        path: "",
        loaded: false,
        chips: &[ChipInfo::new(
            "counter",
            "Test",
            "Counts",
            &[ParamInfo { name: "width", default: "4", description: "Bits", choices: &["4", "100"] }],
            counter,
        )],
    };

    #[test]
    fn a_guest_describes_its_chips() {
        let mut out = Vec::new();
        Guest::new(&PLUGIN).describe(&mut out);
        let mut r = Reader::new(&out);
        assert_eq!((r.str().unwrap(), r.str().unwrap(), r.u32().unwrap()), ("counters", "1.2.3", 1));
        assert_eq!((r.str().unwrap(), r.str().unwrap(), r.str().unwrap()), ("counter", "Test", "Counts"));
        assert_eq!(r.u32().unwrap(), 1);
        assert_eq!((r.str().unwrap(), r.str().unwrap(), r.str().unwrap()), ("width", "4", "Bits"));
        assert_eq!((r.u32().unwrap(), r.str().unwrap(), r.str().unwrap()), (2, "4", "100"));
        assert!(r.u8().is_err());
    }

    /// Builds a counter `width` bits wide and gives its handle.
    fn build(guest: &mut Guest, width: &str) -> u32 {
        let mut request = Vec::new();
        put_u32(&mut request, 1);
        put_str(&mut request, "width");
        put_str(&mut request, width);
        let mut out = Vec::new();
        guest.build(0, &request, &mut out).unwrap();
        let mut r = Reader::new(&out);
        let handle = r.u32().unwrap();
        assert_eq!(r.str().unwrap(), "counter");
        assert_eq!(r.u32().unwrap(), 2);
        assert_eq!((r.str().unwrap(), r.u32().unwrap(), r.u8().unwrap()), ("clk", 1, 0));
        assert_eq!((r.u8().unwrap(), r.u8().unwrap()), (0, 0));
        assert_eq!((r.str().unwrap(), r.u32().unwrap(), r.u8().unwrap()), ("q", width.parse().unwrap(), 1));
        assert_eq!((r.u8().unwrap(), r.u8().unwrap()), (0, 0));
        assert_eq!(
            (r.u64().unwrap(), r.u64().unwrap(), r.u8().unwrap(), r.u8().unwrap()),
            (0, 0, 0, SEQUENTIAL)
        );
        // Not a device.
        assert_eq!(r.u8().unwrap(), 0);
        assert!(r.u8().is_err());
        handle
    }

    /// Drives, as (pin, delay, value).
    type Drives = Vec<(u32, Option<u64>, Value)>;

    /// Evaluates the counter with `clk` at `now`: its drives, as (pin,
    /// delay, value), and wake-ups.
    fn eval(
        guest: &mut Guest,
        handle: u32,
        flags: u8,
        now: Time,
        clk: Logic,
        width: u32,
    ) -> (Drives, Vec<u64>) {
        let mut request = vec![flags];
        put_u64(&mut request, now);
        put_value(&mut request, &Value::bit(clk));
        let mut out = Vec::new();
        guest.eval(handle, &request, &mut out).unwrap();
        let mut r = Reader::new(&out);
        let drives = (0..r.u32().unwrap())
            .map(|_| {
                let pin = r.u32().unwrap();
                let delay = if r.u8().unwrap() == 1 { Some(r.u64().unwrap()) } else { None };
                (pin, delay, r.value(width).unwrap())
            })
            .collect();
        let wakes = (0..r.u32().unwrap()).map(|_| r.u64().unwrap()).collect();
        (drives, wakes)
    }

    #[test]
    fn a_guest_runs_its_parts_and_copies_them() {
        let mut guest = Guest::new(&PLUGIN);
        let a = build(&mut guest, "100");
        assert_eq!(
            eval(&mut guest, a, INIT, 0, Logic::Zero, 100),
            (vec![(1, None, Value::zero(100))], vec![])
        );
        assert_eq!(
            eval(&mut guest, a, 0, 50, Logic::One, 100),
            (vec![(1, Some(3), Value::from_u64(100, 1))], vec![60])
        );
        let copy = guest.snapshot(a).unwrap();
        assert_eq!(eval(&mut guest, a, WAKEUP, 60, Logic::Zero, 100), (vec![], vec![]));
        assert_eq!(eval(&mut guest, a, 0, 70, Logic::One, 100).0[0].2, Value::from_u64(100, 2));
        // The copy counts on from where it was copied.
        assert_eq!(eval(&mut guest, copy, 0, 80, Logic::Zero, 100), (vec![], vec![]));
        assert_eq!(eval(&mut guest, copy, 0, 90, Logic::One, 100).0[0].2, Value::from_u64(100, 2));
        guest.drop_part(copy);
        assert!(guest.eval(copy, &[], &mut Vec::new()).is_err());
        // A dropped part's handle is used again.
        assert_eq!(guest.snapshot(a).unwrap(), copy);
    }

    #[test]
    fn bad_requests_are_errors() {
        let mut guest = Guest::new(&PLUGIN);
        let mut out = Vec::new();
        assert!(guest.build(5, &[0, 0, 0, 0], &mut out).unwrap_err().contains("no chip"));
        let mut request = Vec::new();
        put_u32(&mut request, 1);
        put_str(&mut request, "colour");
        put_str(&mut request, "red");
        assert!(guest.build(0, &request, &mut out).unwrap_err().contains("colour"));
        assert!(guest.build(0, &[255, 255, 255, 255], &mut out).unwrap_err().contains("cut short"));
        let a = build(&mut guest, "4");
        assert!(guest.eval(a, &[0, 1, 2], &mut out).unwrap_err().contains("cut short"));
    }
}
