//! Running a module. It gets no WASI and no imports but three functions, a fixed amount of
//! work ("fuel") and a fixed amount of memory.
//!
//! The module imports from `"opensearch"`:
//! - `log(ptr, len)`
//! - `get_input(ptr, capacity) -> length`: writes the input if it fits, and returns its length
//! - `set_output(ptr, len)`
//!
//! and exports its memory as `memory` and a function `run` with no arguments or results.

use wasmi::{
    Caller, Config, EnforcedLimits, Engine, Extern, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TrapCode,
};

use super::AddonError;
use crate::text;

const HOST: &str = "opensearch";
const FUEL: u64 = 100_000_000;
const MEMORY_BYTES: usize = 16 * 1024 * 1024;
const TABLE_ELEMENTS: usize = 10_000;
pub(crate) const MAX_OUTPUT: usize = 256 * 1024;
const MAX_LOG_LINES: usize = 100;
const MAX_LOG_LINE: usize = 500;
const MAX_HOST_CALLS: u32 = 10_000;
/// Fuel a call costs, and bytes copied per unit of fuel.
const CALL_FUEL: u64 = 100;
const BYTES_PER_FUEL: u64 = 8;

struct State {
    input: Vec<u8>,
    output: Vec<u8>,
    log: Vec<String>,
    calls: u32,
    limits: StoreLimits,
}

pub(crate) struct Ran {
    pub output: Vec<u8>,
    pub log: Vec<String>,
}

fn stop(why: &'static str) -> wasmi::Error {
    wasmi::Error::new(why)
}

/// The bytes `len` long at `ptr`, if they are inside the memory.
fn span(ptr: u32, len: u32) -> Option<std::ops::Range<usize>> {
    let start = usize::try_from(ptr).ok()?;
    Some(start..start.checked_add(usize::try_from(len).ok()?)?)
}

/// Counts a call into the browser and charges fuel for the copying it causes.
fn charge(caller: &mut Caller<'_, State>, bytes: usize) -> Result<Memory, wasmi::Error> {
    caller.data_mut().calls += 1;
    if caller.data().calls > MAX_HOST_CALLS {
        return Err(stop("too many calls"));
    }
    let cost = CALL_FUEL + bytes as u64 / BYTES_PER_FUEL;
    let fuel = caller.get_fuel()?;
    let Some(left) = fuel.checked_sub(cost) else {
        return Err(wasmi::Error::from(TrapCode::OutOfFuel));
    };
    caller.set_fuel(left)?;
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| stop("no memory"))
}

fn linker(engine: &Engine) -> Result<Linker<State>, wasmi::errors::LinkerError> {
    let mut linker = Linker::new(engine);
    linker.func_wrap(
        HOST,
        "log",
        |mut caller: Caller<'_, State>, ptr: u32, len: u32| -> Result<(), wasmi::Error> {
            let memory = charge(&mut caller, (len as usize).min(MAX_LOG_LINE))?;
            let line = span(ptr, len)
                .and_then(|r| memory.data(&caller).get(r))
                .ok_or_else(|| stop("outside memory"))?;
            let line = &line[..line.len().min(MAX_LOG_LINE)];
            let line = text::line(&String::from_utf8_lossy(line), MAX_LOG_LINE);
            if caller.data().log.len() < MAX_LOG_LINES {
                caller.data_mut().log.push(line);
            }
            Ok(())
        },
    )?;
    linker.func_wrap(
        HOST,
        "get_input",
        |mut caller: Caller<'_, State>, ptr: u32, capacity: u32| -> Result<u32, wasmi::Error> {
            let length = caller.data().input.len();
            let fits = length <= capacity as usize;
            let memory = charge(&mut caller, if fits { length } else { 0 })?;
            let length = u32::try_from(length).map_err(|_| stop("input too long"))?;
            if fits {
                let (data, state) = memory.data_and_store_mut(&mut caller);
                span(ptr, length)
                    .and_then(|r| data.get_mut(r))
                    .ok_or_else(|| stop("outside memory"))?
                    .copy_from_slice(&state.input);
            }
            Ok(length)
        },
    )?;
    linker.func_wrap(
        HOST,
        "set_output",
        |mut caller: Caller<'_, State>, ptr: u32, len: u32| -> Result<(), wasmi::Error> {
            if len as usize > MAX_OUTPUT {
                return Err(stop("output too long"));
            }
            let memory = charge(&mut caller, len as usize)?;
            let output = span(ptr, len)
                .and_then(|r| memory.data(&caller).get(r))
                .ok_or_else(|| stop("outside memory"))?
                .to_vec();
            caller.data_mut().output = output;
            Ok(())
        },
    )?;
    Ok(linker)
}

fn engine() -> Engine {
    let mut config = Config::default();
    config
        .consume_fuel(true)
        .ignore_custom_sections(true)
        .enforced_limits(EnforcedLimits::strict());
    Engine::new(&config)
}

/// Checks that the bytes are a module that asks for nothing but the three functions.
pub(crate) fn validate(wasm: &[u8]) -> Result<(), AddonError> {
    compile(&engine(), wasm).map(|_| ())
}

fn compile(engine: &Engine, wasm: &[u8]) -> Result<Module, AddonError> {
    // The binary format only: a text module would be a second parser to trust.
    if !wasm.starts_with(b"\0asm") {
        return Err(AddonError::BadModule);
    }
    let module = Module::new(engine, wasm).map_err(|_| AddonError::BadModule)?;
    let offered = |name: &str| ["log", "get_input", "set_output"].contains(&name);
    if module
        .imports()
        .any(|i| i.module() != HOST || !offered(i.name()) || i.ty().func().is_none())
    {
        return Err(AddonError::WantsMore);
    }
    Ok(module)
}

pub(crate) fn run(wasm: &[u8], input: Vec<u8>) -> Result<Ran, AddonError> {
    let engine = engine();
    let module = compile(&engine, wasm)?;
    let limits = StoreLimitsBuilder::new()
        .memory_size(MEMORY_BYTES)
        .table_elements(TABLE_ELEMENTS)
        .instances(1)
        .memories(1)
        .tables(1)
        .build();
    let mut store = Store::new(
        &engine,
        State {
            input,
            output: Vec::new(),
            log: Vec::new(),
            calls: 0,
            limits,
        },
    );
    store.limiter(|state| &mut state.limits);
    store.set_fuel(FUEL).map_err(|_| AddonError::Crashed)?;

    let failed = |e: wasmi::Error| match e.as_trap_code() {
        Some(TrapCode::OutOfFuel) => AddonError::TooMuchWork,
        _ => AddonError::Crashed,
    };
    let linker = linker(&engine).map_err(|_| AddonError::Crashed)?;
    let instance = linker
        .instantiate_and_start(&mut store, &module)
        .map_err(failed)?;
    instance
        .get_typed_func::<(), ()>(&store, "run")
        .map_err(|_| AddonError::BadModule)?
        .call(&mut store, ())
        .map_err(failed)?;
    let state = store.into_data();
    Ok(Ran {
        output: state.output,
        log: state.log,
    })
}
