//! The Rust a package carries in its module ([`tilolang::meta::RUST_SECTION`]), run as the
//! package's engine: what answers its `engine.call` and draws its `engine.view`.
//!
//! The package's crate is built against the `tilolang-rust` SDK, which exports one buffer and one
//! call (`tilolang_rust_buffer(len) -> address`, `tilolang_rust_call(len) -> address << 32 | answer
//! length`) and the version of that interface (`tilolang_rust_abi() -> 1`). The module imports
//! nothing, and loading refuses one that imports anything: it has no clock, no files, no network,
//! no store and no host to ask. It computes from what it is handed and answers, so it holds less
//! authority than the package's tilolang code, whose every reach is a host call the authority
//! decides; what its views run are actions the tilolang view handed it. It runs in this process,
//! the package's own, under `tilo_wasm_host`'s fuel and memory limits, and an instance whose call
//! failed is dropped and a fresh one started for the next.
//!
//! It is registered with [`tilolang_engine`] when the package is loaded, under the package's own
//! app id and no other's, so the same dispatch that answers every engine answers it.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tilo_wasm_host::wasmi as host;
use tilo_wasm_host::{Failure, ImportPolicy, Limits};
use wasmi::{Engine, Linker, Memory, Module, Store, StoreLimits, TypedFunc};

/// The interface version this runtime reads: what `tilolang_rust_abi` answers.
pub const ABI: u32 = 1;

/// Fuel one call may burn: far past what drawing a view or answering an op takes, short enough
/// that a looping crate is stopped within a second or two.
pub const FUEL_PER_CALL: u64 = 2_000_000_000;

/// Linear memory one package's Rust may hold, bytes.
pub const MAX_MEMORY: usize = 256 << 20;

/// Largest answer read back, bytes.
pub const MAX_ANSWER: usize = 32 << 20;

const LIMITS: Limits = Limits {
    fuel_per_call: FUEL_PER_CALL,
    // On wasmi a call is bounded by its fuel alone; the deadline bounds it where it runs compiled.
    deadline: Some(Duration::from_secs(2)),
    max_memory_bytes: MAX_MEMORY,
    max_memories: 1,
    max_tables: 1,
    max_instances: 1,
};

const ABI_EXPORT: &str = "tilolang_rust_abi";
const BUFFER: &str = "tilolang_rust_buffer";
const CALL: &str = "tilolang_rust_call";
const MEMORY: &str = "memory";

/// One running instance of the package's module.
struct Guest {
    store: Store<StoreLimits>,
    memory: Memory,
    buffer: TypedFunc<u32, u32>,
    call: TypedFunc<u32, u64>,
}

impl Guest {
    fn start(engine: &Engine, module: &Module) -> Result<Self, Failure> {
        let mut store = host::store(engine, host::store_limits(&LIMITS), &LIMITS)?;
        let instance = Linker::<StoreLimits>::new(engine)
            .instantiate_and_start(&mut store, module)
            .map_err(|error| host::classify(&error))?;
        let memory = instance
            .get_memory(&store, MEMORY)
            .ok_or_else(|| Failure::NoExport(MEMORY.to_owned()))?;
        let abi = instance
            .get_typed_func::<(), u32>(&store, ABI_EXPORT)
            .map_err(|_| Failure::NoExport(format!("{ABI_EXPORT}() -> i32")))?;
        let version = abi
            .call(&mut store, ())
            .map_err(|error| host::classify(&error))?;
        if version != ABI {
            return Err(Failure::Link(format!(
                "it was built for version {version} of the package Rust interface, and this \
                 runtime reads version {ABI}: build it again against this SDK"
            )));
        }
        let buffer = instance
            .get_typed_func::<u32, u32>(&store, BUFFER)
            .map_err(|_| Failure::NoExport(format!("{BUFFER}(i32) -> i32")))?;
        let call = instance
            .get_typed_func::<u32, u64>(&store, CALL)
            .map_err(|_| Failure::NoExport(format!("{CALL}(i32) -> i64")))?;
        Ok(Self {
            store,
            memory,
            buffer,
            call,
        })
    }

    /// Send `request` and read the answer.
    fn exchange(&mut self, request: &[u8]) -> Result<Vec<u8>, Failure> {
        let len = u32::try_from(request.len())
            .map_err(|_| Failure::Trap("the request is larger than a wasm address".to_owned()))?;
        host::begin(&mut self.store, &LIMITS)?;
        let at = self
            .buffer
            .call(&mut self.store, len)
            .map_err(|error| host::classify(&error))?;
        self.memory
            .write(
                &mut self.store,
                usize::try_from(at).unwrap_or(usize::MAX),
                request,
            )
            .map_err(|error| Failure::Trap(error.to_string()))?;
        let answer = self
            .call
            .call(&mut self.store, len)
            .map_err(|error| host::classify(&error))?;
        let at = usize::try_from(answer >> 32).unwrap_or(usize::MAX);
        let len = usize::try_from(answer & u64::from(u32::MAX)).unwrap_or(usize::MAX);
        if len > MAX_ANSWER {
            return Err(Failure::Trap(format!(
                "the answer claims {len} bytes, past the {MAX_ANSWER} the runtime reads"
            )));
        }
        let mut bytes = vec![0; len];
        self.memory
            .read(&self.store, at, &mut bytes)
            .map_err(|error| Failure::Trap(error.to_string()))?;
        Ok(bytes)
    }
}

/// A package's Rust, as the engine of its app.
pub struct Carried {
    app: String,
    engine: Engine,
    module: Module,
    /// The running instance; none until the first ask, and none again after a call failed.
    guest: Mutex<Option<Guest>>,
}

impl Carried {
    /// The module `bytes`, compiled and started once to read its interface version.
    ///
    /// # Errors
    ///
    /// The bytes are no wasm module, the module imports anything, or it is not built against an
    /// SDK whose interface this runtime reads.
    pub fn load(app: &str, bytes: &[u8]) -> Result<Self, String> {
        let engine = host::engine(host::Translation::Lazy);
        let refused = |failure: Failure| format!("the Rust {app} carries does not load: {failure}");
        let module = host::compile(&engine, bytes, ImportPolicy::None).map_err(refused)?;
        let guest = Guest::start(&engine, &module).map_err(refused)?;
        Ok(Self {
            app: app.to_owned(),
            engine,
            module,
            guest: Mutex::new(Some(guest)),
        })
    }

    fn guest(&self) -> MutexGuard<'_, Option<Guest>> {
        self.guest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// One ask of the package's Rust: an op (`view` false) or a view.
    fn ask(&self, view: bool, name: &str, input: &str) -> Result<String, String> {
        let request = serde_json::json!({ "view": view, "name": name, "input": input });
        let request = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
        let mut held = self.guest();
        let failed = |failure: Failure| format!("the Rust {} carries stopped: {failure}", self.app);
        if held.is_none() {
            *held = Some(Guest::start(&self.engine, &self.module).map_err(failed)?);
        }
        let Some(guest) = held.as_mut() else {
            return Err(format!("the Rust {} carries is not running", self.app));
        };
        let answer = guest.exchange(&request);
        if !tilo_wasm_host::reusable(&answer) {
            // A call that failed may have stopped part way through writing the module's memory:
            // the next ask starts a fresh instance, as the app's state is its resources'.
            *held = None;
        }
        drop(held);
        let answer: serde_json::Value = serde_json::from_slice(&answer.map_err(failed)?)
            .map_err(|error| format!("the Rust {} carries answered no JSON: {error}", self.app))?;
        if let Some(ok) = answer.get("ok").and_then(serde_json::Value::as_str) {
            return Ok(ok.to_owned());
        }
        Err(answer
            .get("err")
            .and_then(serde_json::Value::as_str)
            .map_or_else(
                || {
                    format!(
                        "the Rust {} carries answered neither `ok` nor `err`",
                        self.app
                    )
                },
                str::to_owned,
            ))
    }
}

impl tilolang_engine::Provider for Carried {
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        self.ask(false, op, input)
    }

    fn view(&self, name: &str, input: &str) -> Result<String, String> {
        self.ask(true, name, input)
    }
}

/// Register the Rust the package module `wasm` of `app` carries as the engine of `app`; nothing
/// for a module that carries none.
///
/// # Errors
///
/// The module does not load ([`Carried::load`]), or this process runs an engine of `app` itself.
pub fn register(app: &str, wasm: &[u8]) -> Result<(), String> {
    let Some(rust) = tilolang::meta::rust_from_wasm(wasm) else {
        return Ok(());
    };
    let carried = Carried::load(app, rust)?;
    tilolang_engine::register_carried(app, Arc::new(carried))
}
