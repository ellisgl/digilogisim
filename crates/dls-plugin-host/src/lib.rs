//! Loads plugins compiled to WASM modules at run time: with
//! [wasmtime](https://wasmtime.dev/) on desktop, and the browser's own
//! engine in the web build.
//!
//! [`load`] reads a module's chips and installs them as a plugin
//! ([`dls_parts::library::install`]), so a circuit places them by name as
//! any other. Each part built from one is a [`Component`] that runs in the
//! module: the module is sandboxed, so a downloaded part cannot touch the
//! host's files, and one file works on every platform. A call into the
//! module costs more than a call to a part built in, which matters for
//! small parts more than for large ones. See `dls_plugin_api::module` for
//! what passes between them.
//!
//! A call into a module may make only so many turns of its loops: a part
//! that never returns is stopped, and the plugin with it, rather than
//! stopping the program. A plugin stopped so, or by a panic, starts
//! afresh when a chip of it is next built; [`take_errors`] gives what
//! went wrong.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

use dls_core::{Component, Delay, DelayMode, Device, EvalContext, Picture, PinDir, PinSpec, Strength, Value};
use dls_parts::library::{self, ChipInfo, ChipParams, ParamInfo, Plugin};
use dls_plugin_api::module::{
    ABI_VERSION, CLOCK, DELAY, ERR, INIT, KEYS, NEW, NONE, OK, PASS, PICTURE, Reader, SAME, SEQUENTIAL,
    TIMELESS, WAKEUP, pin_dir, put_str, put_u8, put_u32, put_u64, put_value,
};

mod limit;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
use native::Instance;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
use web::Instance;

/// A function the module exports.
#[derive(Clone, Copy, Debug)]
enum Export {
    AbiVersion,
    Buffer,
    Plugin,
    Build,
    Eval,
    Picture,
    Snapshot,
    Drop,
    Panic,
}

impl Export {
    const ALL: [Export; 9] = [
        Export::AbiVersion,
        Export::Buffer,
        Export::Plugin,
        Export::Build,
        Export::Eval,
        Export::Picture,
        Export::Snapshot,
        Export::Drop,
        Export::Panic,
    ];

    fn name(self) -> &'static str {
        match self {
            Export::AbiVersion => "dls_abi_version",
            Export::Buffer => "dls_buffer",
            Export::Plugin => "dls_plugin",
            Export::Build => "dls_build",
            Export::Eval => "dls_eval",
            Export::Picture => "dls_picture",
            Export::Snapshot => "dls_snapshot",
            Export::Drop => "dls_drop",
            Export::Panic => "dls_panic",
        }
    }
}

/// A loaded module, with the request buffer it keeps.
struct Module {
    instance: Instance,
    /// The request buffer's address and length, once asked for.
    buffer: (u32, u32),
    /// The last answer.
    answer: Vec<u8>,
    /// Set once the module has trapped: its state may be broken.
    trapped: bool,
    /// How many times the module was started again after it trapped: a
    /// part of an earlier start is no longer in it.
    start: u32,
}

/// What a call into a module that trapped before says.
const STOPPED: &str = "the plugin stopped after an error";

/// What the parts in modules have said went wrong, until asked for.
static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Takes what the parts in modules have said went wrong since this was
/// last called: a part that fails drives `X` from then on, and a plugin
/// one of whose parts panicked or never returned runs no more until a
/// chip of it is next built.
pub fn take_errors() -> Vec<String> {
    std::mem::take(&mut *ERRORS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Keeps what went wrong in a part of type `type_name` for
/// [`take_errors`], and says it.
fn report(type_name: &str, error: &str) {
    let said = format!("{type_name}: {error}");
    eprintln!("{said}");
    ERRORS.lock().unwrap_or_else(|e| e.into_inner()).push(said);
}

type Shared = Arc<Mutex<Module>>;

fn lock(module: &Shared) -> MutexGuard<'_, Module> {
    module.lock().unwrap_or_else(|e| e.into_inner())
}

impl Module {
    fn new(instance: Instance) -> Module {
        Module { instance, buffer: (0, 0), answer: Vec::new(), trapped: false, start: 0 }
    }

    /// Starts a module that trapped afresh, for parts built from now on.
    /// Those it had are gone.
    fn restart(&mut self) -> Result<(), String> {
        let instance = self.instance.again()?;
        *self = Module { start: self.start + 1, ..Module::new(instance) };
        // The module's side starts when it is asked for its chips.
        self.ask(Export::Plugin, None, None)
    }

    /// Calls `export`. On a trap, says that the call ran too long (see
    /// [`limit`]), or what the module's last panic said, if it said
    /// anything.
    fn call(&mut self, export: Export, arg: Option<u32>) -> Result<u32, String> {
        if self.trapped {
            return Err(STOPPED.into());
        }
        self.instance.call(export, arg).map_err(|trap| {
            self.trapped = true;
            // Asked before the module is called again, which fills it.
            if self.instance.budget() == Some(0) {
                return "the plugin was stopped: a part of it ran too long, as one that never returns would"
                    .to_string();
            }
            let said = self
                .instance
                .call(Export::Panic, None)
                .ok()
                .and_then(|at| self.frame(at).ok())
                .map(|_| String::from_utf8_lossy(&self.answer).into_owned())
                .filter(|s| !s.is_empty());
            match said {
                Some(said) => format!("the plugin panicked: {said}"),
                None => format!("the plugin failed: {trap}"),
            }
        })
    }

    /// Puts `request` in the module's request buffer.
    fn request(&mut self, request: &[u8]) -> Result<(), String> {
        let len = request.len() as u32;
        if self.buffer.1 < len || self.buffer.1 == 0 {
            let at = self.call(Export::Buffer, Some(len.max(64)))?;
            self.buffer = (at, len.max(64));
        }
        self.instance.write(self.buffer.0, request)
    }

    /// Reads the answer frame at `at` into `self.answer`; an error frame
    /// is an error.
    fn frame(&mut self, at: u32) -> Result<(), String> {
        let mut head = [0; 5];
        self.instance.read(at, &mut head)?;
        let len = u32::from_le_bytes(head[..4].try_into().unwrap());
        if len == 0 {
            return Err("the plugin gave an empty answer".into());
        }
        self.answer.resize(len as usize - 1, 0);
        self.instance.read(at + 5, &mut self.answer)?;
        match head[4] {
            OK => Ok(()),
            ERR => Err(String::from_utf8_lossy(&self.answer).into_owned()),
            s => Err(format!("the plugin gave status {s}")),
        }
    }

    /// Sends `request` (if any) to `export`, and reads its answer into
    /// `self.answer`.
    fn ask(&mut self, export: Export, arg: Option<u32>, request: Option<&[u8]>) -> Result<(), String> {
        if let Some(request) = request {
            self.request(request)?;
        }
        let at = self.call(export, arg)?;
        self.frame(at)
    }
}

/// The module and number of each loaded chip, by the address of its
/// [`ChipInfo`].
static CHIPS: Mutex<Vec<(usize, Shared, u32)>> = Mutex::new(Vec::new());

/// Type names the modules' parts gave, kept for the life of the program.
static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// The one copy of `name`, kept for the life of the program.
fn intern(name: &str) -> &'static str {
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    match names.get(name) {
        Some(n) => n,
        None => {
            let n = leak(name);
            names.insert(n);
            n
        }
    }
}

/// Held while a module is installed, so that two loads of one module at
/// once give one plugin rather than refusing the second as a clash.
static INSTALLING: Mutex<()> = Mutex::new(());

/// Installs the plugin in the module `instance`, loaded from `path`.
fn install(instance: Instance, path: &str) -> Result<&'static Plugin, String> {
    let _installing = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    let mut module = Module::new(instance);
    let version = module.call(Export::AbiVersion, None)?;
    if version != ABI_VERSION {
        return Err(format!(
            "{path} is a plugin for version {version} of the plugin interface, and this program has version \
             {ABI_VERSION}: build the plugin again with this Digilogisim's dls-plugin-api"
        ));
    }
    module.ask(Export::Plugin, None, None)?;
    let answer = std::mem::take(&mut module.answer);
    let mut r = Reader::new(&answer);
    let package = r.str()?.to_string();
    let version = r.str()?.to_string();
    if let Some(p) = library::installed().into_iter().find(|p| p.package == package) {
        if p.loaded && p.path == path {
            return Ok(p);
        }
        return Err(format!(
            "the plugin {package} is {} already",
            if p.loaded { format!("loaded from {}", p.path) } else { "built in".to_string() }
        ));
    }
    let mut chips = Vec::new();
    for _ in 0..r.count(16)? {
        let (name, category, description) = (leak(r.str()?), leak(r.str()?), leak(r.str()?));
        let mut params = Vec::new();
        for _ in 0..r.count(16)? {
            let (name, default, description) = (leak(r.str()?), leak(r.str()?), leak(r.str()?));
            let mut choices = Vec::new();
            for _ in 0..r.count(4)? {
                choices.push(leak(r.str()?));
            }
            let choices = Box::leak(choices.into_boxed_slice());
            params.push(ParamInfo { name, default, description, choices });
        }
        let params = Box::leak(params.into_boxed_slice());
        chips.push(ChipInfo::new(name, category, description, params, build));
    }
    let chips: &'static [ChipInfo] = Box::leak(chips.into_boxed_slice());
    let plugin: &'static Plugin = Box::leak(Box::new(Plugin {
        package: leak(&package),
        krate: leak(&package.replace('-', "_")),
        version: leak(&version),
        path: leak(path),
        chips,
        loaded: true,
    }));
    let module = Arc::new(Mutex::new(module));
    {
        let mut all = CHIPS.lock().unwrap_or_else(|e| e.into_inner());
        for (i, chip) in chips.iter().enumerate() {
            all.push((chip as *const ChipInfo as usize, module.clone(), i as u32));
        }
    }
    library::install(plugin)?;
    Ok(plugin)
}

/// The module `bytes` with a limit on the work a call into it may do, so
/// that a part that never returns is stopped (see [`limit`]).
fn limited(bytes: &[u8]) -> Result<Vec<u8>, String> {
    limit::limit(bytes, limit::TURNS).map_err(|e| format!("not a WASM module that can be a plugin: {e}"))
}

/// Loads the plugin in the WASM module `bytes`, read from `path`, and
/// installs its chips. Loading a module from the same path again gives
/// the plugin loaded before; a plugin with the name of one built in or
/// loaded from elsewhere, or with a chip whose name is taken, is refused.
#[cfg(not(target_arch = "wasm32"))]
pub fn load(bytes: &[u8], path: &str) -> Result<&'static Plugin, String> {
    let bytes = limited(bytes).map_err(|e| format!("{path}: {e}"))?;
    install(native::Instance::new(&bytes).map_err(|e| format!("{path}: {e}"))?, path)
        .map_err(|e| format!("{path}: {e}"))
}

/// Loads the plugin in the WASM module `bytes`, read from `path`, and
/// installs its chips. Loading a module from the same path again gives
/// the plugin loaded before; a plugin with the name of one built in or
/// loaded from elsewhere, or with a chip whose name is taken, is refused.
#[cfg(target_arch = "wasm32")]
pub async fn load(bytes: &[u8], path: &str) -> Result<&'static Plugin, String> {
    let bytes = limited(bytes).map_err(|e| format!("{path}: {e}"))?;
    install(web::Instance::new(&bytes).await.map_err(|e| format!("{path}: {e}"))?, path)
        .map_err(|e| format!("{path}: {e}"))
}

/// [`load`], reading the module from the file `path`.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_file(path: &std::path::Path) -> Result<&'static Plugin, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    load(&bytes, &path.display().to_string())
}

/// Builds a loaded chip, in its module.
fn build(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    let chip = p.chip();
    let key = chip as *const ChipInfo as usize;
    let (module, index) = CHIPS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(k, ..)| *k == key)
        .map(|(_, m, i)| (m.clone(), *i))
        .ok_or_else(|| format!("the {} was not loaded from a module", chip.name))?;
    let mut request = Vec::new();
    put_u32(&mut request, chip.params.len() as u32);
    for param in chip.params {
        put_str(&mut request, param.name);
        put_str(&mut request, p.get(param.name));
    }
    let mut m = lock(&module);
    if m.trapped {
        // A new circuit, or the same one built again, gets the plugin
        // afresh.
        m.restart().map_err(|e| format!("{STOPPED}, and cannot be started again: {e}"))?;
    }
    let start = m.start;
    m.ask(Export::Build, Some(index), Some(&request))?;
    let mut r = Reader::new(&m.answer);
    let handle = r.u32()?;
    let type_name = intern(r.str()?);
    let mut pins = Vec::new();
    for _ in 0..r.count(11)? {
        let name = r.str()?.to_string();
        let width = r.u32()?;
        let dir = pin_dir(r.u8()?)?;
        let strength = if r.u8()? == 1 { Strength::Weak } else { Strength::Strong };
        let sampled = r.u8()? == 1;
        if width == 0 {
            return Err(format!("the {} has a pin {name} of no bits", chip.name));
        }
        pins.push(PinSpec { name: name.into(), width, dir, strength, sampled });
    }
    let (rise, fall) = (r.u64()?, r.u64()?);
    let mode = if r.u8()? == 1 { DelayMode::Transport } else { DelayMode::Inertial };
    let flags = r.u8()?;
    let device = r.u8()?;
    drop(m);
    Ok(Box::new(Part {
        module,
        start,
        handle,
        type_name,
        pins: pins.into(),
        delay: Delay { rise, fall, mode },
        flags,
        device,
        keys: Vec::new(),
        shown: None,
        request: Vec::new(),
        broken: false,
    }))
}

/// A part that runs in a module.
struct Part {
    module: Shared,
    /// Which start of the module the part is in (see [`Module::start`]).
    start: u32,
    handle: u32,
    type_name: &'static str,
    pins: Arc<[PinSpec]>,
    delay: Delay,
    flags: u8,
    /// [`PICTURE`] | [`KEYS`]: what the part has as a [`Device`].
    device: u8,
    /// Keys typed since the part was last evaluated: they go with its
    /// next evaluation.
    keys: Vec<u8>,
    /// The part's picture as last fetched from the module.
    shown: Option<Shown>,
    /// Reused for each evaluation's request.
    request: Vec<u8>,
    /// Set after an error: the part then drives `X` and does nothing more.
    broken: bool,
}

impl Part {
    fn run(&mut self, ctx: &mut EvalContext<'_>, init: bool) {
        if self.broken {
            return;
        }
        if let Err(e) = self.try_run(ctx, init) {
            // One part says what stopped a plugin, not each part of it.
            if e != STOPPED {
                report(self.type_name, &e);
            }
            self.broken = true;
            for (i, pin) in self.pins.iter().enumerate() {
                if pin.dir == PinDir::Pass {
                    // An open contact.
                    ctx.drive_pass(i, Value::z(pin.width), Value::z(pin.width), 0);
                } else if pin.is_output() {
                    ctx.drive(i, Value::x(pin.width));
                }
            }
        }
    }

    fn try_run(&mut self, ctx: &mut EvalContext<'_>, init: bool) -> Result<(), String> {
        let now = ctx.now();
        let request = &mut self.request;
        request.clear();
        put_u8(request, if init { INIT } else { 0 } | if ctx.is_wakeup() { WAKEUP } else { 0 });
        put_u64(request, now);
        for (i, pin) in self.pins.iter().enumerate() {
            if pin.is_input() {
                put_value(request, ctx.input(i));
            }
            if pin.dir == PinDir::Pass {
                let (strong, weak) = ctx.others(i);
                put_value(request, &strong);
                put_value(request, &weak);
            }
        }
        if self.device & KEYS != 0 {
            put_u32(request, self.keys.len() as u32);
            request.append(&mut self.keys);
        }
        let mut m = lock(&self.module);
        if m.start != self.start {
            return Err(STOPPED.into());
        }
        m.ask(Export::Eval, Some(self.handle), Some(&self.request))?;
        let mut r = Reader::new(&m.answer);
        for _ in 0..r.count(13)? {
            let pin = r.u32()? as usize;
            let flags = r.u8()?;
            let delay = if flags & DELAY != 0 { Some(r.u64()?) } else { None };
            let spec = self
                .pins
                .get(pin)
                .filter(|p| p.is_output())
                .ok_or(format!("drove pin {pin}, not an output"))?;
            let value = r.value(spec.width)?;
            if flags & PASS != 0 {
                if spec.dir != PinDir::Pass {
                    return Err(format!("drove pin {pin} as a pass pin, which it is not"));
                }
                let weak = r.value(spec.width)?;
                ctx.drive_pass(pin, value, weak, delay.unwrap_or(0));
                continue;
            }
            match delay {
                None => ctx.drive(pin, value),
                Some(d) => ctx.drive_after(pin, value, d),
            }
        }
        for _ in 0..r.count(8)? {
            ctx.wake_after(r.u64()?.saturating_sub(now));
        }
        Ok(())
    }
}

impl Component for Part {
    fn type_name(&self) -> &'static str {
        self.type_name
    }

    fn pins(&self) -> Vec<PinSpec> {
        self.pins.to_vec()
    }

    fn default_delay(&self) -> Delay {
        self.delay
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx, true);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx, false);
    }

    fn is_sequential(&self) -> bool {
        self.flags & SEQUENTIAL != 0
    }

    fn is_timeless(&self) -> bool {
        self.flags & TIMELESS != 0
    }

    fn is_clock_source(&self) -> bool {
        self.flags & CLOCK != 0
    }

    fn snapshot(&self) -> Option<Box<dyn Component>> {
        if self.broken {
            return None;
        }
        let mut m = lock(&self.module);
        if m.start != self.start {
            return None;
        }
        m.ask(Export::Snapshot, Some(self.handle), None).ok()?;
        let handle = Reader::new(&m.answer).u32().ok()?;
        drop(m);
        Some(Box::new(Part {
            module: self.module.clone(),
            start: self.start,
            handle,
            type_name: self.type_name,
            pins: self.pins.clone(),
            delay: self.delay,
            flags: self.flags,
            device: self.device,
            keys: self.keys.clone(),
            shown: None,
            request: Vec::new(),
            broken: false,
        }))
    }

    fn device(&mut self) -> Option<&mut dyn Device> {
        if self.device == 0 {
            return None;
        }
        Some(self)
    }
}

/// A picture as a module gave it.
struct Shown {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
    frames: u64,
    aspect: f32,
}

/// The most pixels a picture may have: a module that says it has more is
/// not believed.
const MOST_PIXELS: usize = 1 << 24;

impl Part {
    /// Brings `self.shown` up to date with the picture the part shows in
    /// its module.
    fn fetch_picture(&mut self) -> Result<(), String> {
        let request = &mut self.request;
        request.clear();
        put_u8(request, self.shown.is_some() as u8);
        put_u64(request, self.shown.as_ref().map_or(0, |s| s.frames));
        let mut m = lock(&self.module);
        if m.start != self.start {
            return Err(STOPPED.into());
        }
        m.ask(Export::Picture, Some(self.handle), Some(&self.request))?;
        let mut r = Reader::new(&m.answer);
        match r.u8()? {
            SAME => {}
            NONE => self.shown = None,
            NEW => {
                let (width, height) = (r.u32()? as usize, r.u32()? as usize);
                let (frames, aspect) = (r.u64()?, f32::from_bits(r.u32()?));
                let count = r.count(4)?;
                if width.saturating_mul(height) > MOST_PIXELS || count != width * height {
                    return Err(format!("showed a picture {width} by {height} of {count} pixels"));
                }
                let mut pixels = self.shown.take().map_or_else(Vec::new, |s| s.pixels);
                pixels.clear();
                pixels.reserve(count);
                for _ in 0..count {
                    pixels.push(r.u32()?);
                }
                self.shown = Some(Shown { width, height, pixels, frames, aspect });
            }
            other => return Err(format!("answered {other} when asked for its picture")),
        }
        Ok(())
    }
}

impl Device for Part {
    /// The part's picture, fetched from its module if it has changed.
    fn picture(&mut self) -> Option<Picture<'_>> {
        if self.device & PICTURE == 0 {
            return None;
        }
        if let Err(e) = self.fetch_picture() {
            // Its evaluation says that the plugin stopped.
            if e != STOPPED {
                report(self.type_name, &e);
            }
            self.device &= !PICTURE;
            self.shown = None;
        }
        let shown = self.shown.as_ref()?;
        Some(Picture {
            width: shown.width,
            height: shown.height,
            pixels: &shown.pixels,
            frames: shown.frames,
            aspect: shown.aspect,
        })
    }

    fn takes_keys(&self) -> bool {
        self.device & KEYS != 0
    }

    fn key(&mut self, code: u8) {
        self.keys.push(code);
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let mut m = lock(&self.module);
        // The handle may be another part's since the module started again.
        if m.start == self.start {
            let _ = m.call(Export::Drop, Some(self.handle));
        }
    }
}
