//! Modules run by the browser's own WebAssembly engine, next to the
//! editor's.

use js_sys::{Function, Object, Reflect, Uint8Array, WebAssembly};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::Export;

pub(crate) struct Instance {
    /// The compiled module, to start again.
    module: WebAssembly::Module,
    memory: WebAssembly::Memory,
    /// The counter of [`crate::limit`]: a `WebAssembly.Global`.
    budget: JsValue,
    funcs: Vec<Function>,
}

// The web build has one thread, and a module is only ever used on it.
unsafe impl Send for Instance {}

fn said(e: JsValue) -> String {
    match e.dyn_ref::<js_sys::Error>() {
        Some(e) => String::from(e.message()),
        None => format!("{e:?}"),
    }
}

impl Instance {
    /// Compiles and starts the module: the browser does this
    /// asynchronously, as it must for a module of any size.
    pub(crate) async fn new(bytes: &[u8]) -> Result<Instance, String> {
        let made =
            JsFuture::from(WebAssembly::instantiate_buffer(bytes, &Object::new())).await.map_err(|e| {
                format!("not a WASM module that can run here (it should import nothing): {}", said(e))
            })?;
        let module: WebAssembly::Module = Reflect::get(&made, &"module".into())
            .map_err(said)?
            .dyn_into()
            .map_err(|_| "the browser made no module".to_string())?;
        let instance: WebAssembly::Instance = Reflect::get(&made, &"instance".into())
            .map_err(said)?
            .dyn_into()
            .map_err(|_| "the browser made no instance".to_string())?;
        Instance::start(module, instance)
    }

    /// The module started afresh, with nothing of what it did before. A
    /// browser may refuse to start a large module without waiting.
    pub(crate) fn again(&self) -> Result<Instance, String> {
        let instance = WebAssembly::Instance::new(&self.module, &Object::new()).map_err(said)?;
        Instance::start(self.module.clone(), instance)
    }

    fn start(module: WebAssembly::Module, instance: WebAssembly::Instance) -> Result<Instance, String> {
        let exports = instance.exports();
        let memory = Reflect::get(&exports, &"memory".into())
            .ok()
            .and_then(|m| m.dyn_into::<WebAssembly::Memory>().ok())
            .ok_or("the module has no memory")?;
        let mut funcs = Vec::new();
        for export in Export::ALL {
            let name = export.name();
            let f = Reflect::get(&exports, &name.into())
                .ok()
                .and_then(|f| f.dyn_into::<Function>().ok())
                .ok_or_else(|| format!("not a Digilogisim plugin: it has no {name}"))?;
            funcs.push(f);
        }
        let budget = Reflect::get(&exports, &crate::limit::BUDGET.into()).unwrap_or(JsValue::UNDEFINED);
        Ok(Instance { module, memory, budget, funcs })
    }

    pub(crate) fn call(&mut self, export: Export, arg: Option<u32>) -> Result<u32, String> {
        let f = &self.funcs[export as usize];
        let result = match arg {
            Some(arg) => f.call1(&JsValue::NULL, &JsValue::from(arg)),
            None => f.call0(&JsValue::NULL),
        };
        // An i32 comes back as a signed number.
        Ok(result.map_err(said)?.as_f64().unwrap_or(0.0) as i32 as u32)
    }

    /// What is left of the turns of loops the last call could make.
    pub(crate) fn budget(&mut self) -> Option<u32> {
        Some(Reflect::get(&self.budget, &"value".into()).ok()?.as_f64()? as i32 as u32)
    }

    /// The module's memory from `at`, `len` bytes long. The memory's
    /// buffer is fetched each time: it is replaced when the memory grows.
    fn view(&self, at: u32, len: usize) -> Result<Uint8Array, String> {
        let buffer = self.memory.buffer();
        let size = buffer.unchecked_ref::<js_sys::ArrayBuffer>().byte_length() as usize;
        if (at as usize).checked_add(len).is_none_or(|end| end > size) {
            return Err("the plugin pointed outside its memory".into());
        }
        Ok(Uint8Array::new_with_byte_offset_and_length(&buffer, at, len as u32))
    }

    pub(crate) fn read(&self, at: u32, out: &mut [u8]) -> Result<(), String> {
        self.view(at, out.len())?.copy_to(out);
        Ok(())
    }

    pub(crate) fn write(&mut self, at: u32, data: &[u8]) -> Result<(), String> {
        self.view(at, data.len())?.copy_from(data);
        Ok(())
    }
}
