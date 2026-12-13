//! Modules run by wasmtime, compiled to machine code when loaded.

use std::sync::OnceLock;

use wasmtime::{Engine, Global, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc};

use crate::Export;

/// The most memory a module may have.
const MEMORY_LIMIT: usize = 256 << 20;

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(Engine::default)
}

/// One of the module's functions, by the shape of its call.
enum Func {
    Get(TypedFunc<(), u32>),
    Take(TypedFunc<u32, u32>),
    Put(TypedFunc<u32, ()>),
}

pub(crate) struct Instance {
    /// The compiled module, to start again.
    module: Module,
    store: Store<StoreLimits>,
    memory: Memory,
    /// The counter of [`crate::limit`].
    budget: Option<Global>,
    funcs: Vec<Func>,
}

impl Instance {
    pub(crate) fn new(bytes: &[u8]) -> Result<Instance, String> {
        Instance::start(Module::new(engine(), bytes).map_err(|e| format!("not a WASM module: {e}"))?)
    }

    /// The module started afresh, with nothing of what it did before.
    pub(crate) fn again(&self) -> Result<Instance, String> {
        Instance::start(self.module.clone())
    }

    fn start(module: Module) -> Result<Instance, String> {
        let mut store = Store::new(engine(), StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).build());
        store.limiter(|limits| limits);
        let instance = wasmtime::Instance::new(&mut store, &module, &[])
            .map_err(|e| format!("the module cannot run here (it should import nothing): {e}"))?;
        let memory = instance.get_memory(&mut store, "memory").ok_or("the module has no memory")?;
        let budget = instance.get_global(&mut store, crate::limit::BUDGET);
        let mut funcs = Vec::new();
        for export in Export::ALL {
            let name = export.name();
            let missing = |e: wasmtime::Error| format!("not a Digilogisim plugin: {name}: {e}");
            funcs.push(match export {
                Export::AbiVersion | Export::Plugin | Export::Panic => {
                    Func::Get(instance.get_typed_func(&mut store, name).map_err(missing)?)
                }
                Export::Drop => Func::Put(instance.get_typed_func(&mut store, name).map_err(missing)?),
                _ => Func::Take(instance.get_typed_func(&mut store, name).map_err(missing)?),
            });
        }
        Ok(Instance { module, store, memory, budget, funcs })
    }

    pub(crate) fn call(&mut self, export: Export, arg: Option<u32>) -> Result<u32, String> {
        let arg = arg.unwrap_or(0);
        let result = match &self.funcs[export as usize] {
            Func::Get(f) => f.call(&mut self.store, ()),
            Func::Take(f) => f.call(&mut self.store, arg),
            Func::Put(f) => f.call(&mut self.store, arg).map(|()| 0),
        };
        result.map_err(|e| e.to_string())
    }

    /// What is left of the turns of loops the last call could make.
    pub(crate) fn budget(&mut self) -> Option<u32> {
        Some(self.budget?.get(&mut self.store).i32()? as u32)
    }

    fn range(&self, at: u32, len: usize) -> Result<std::ops::Range<usize>, String> {
        let start = at as usize;
        let end = start.checked_add(len).filter(|&e| e <= self.memory.data_size(&self.store));
        end.map(|end| start..end).ok_or_else(|| "the plugin pointed outside its memory".to_string())
    }

    pub(crate) fn read(&self, at: u32, out: &mut [u8]) -> Result<(), String> {
        let range = self.range(at, out.len())?;
        out.copy_from_slice(&self.memory.data(&self.store)[range]);
        Ok(())
    }

    pub(crate) fn write(&mut self, at: u32, data: &[u8]) -> Result<(), String> {
        let range = self.range(at, data.len())?;
        self.memory.data_mut(&mut self.store)[range].copy_from_slice(data);
        Ok(())
    }
}
