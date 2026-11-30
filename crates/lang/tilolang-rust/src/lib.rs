//! The Rust a tilolang package carries.
//!
//! A package names its crate in its `app` header (`app com.example.hello "Hello" (rust:
//! "rust")`). `tilolang build` compiles the crate to `wasm32-unknown-unknown` and carries the
//! module in the package's own, so it is signed, installed and run with the package on every
//! platform Tilo runs on. The runtime runs it in the package's wasm sandbox and links it nothing:
//! it has no clock, files, network or store, and computes only from what the package's tilolang
//! hands it.
//!
//! It answers two things, both asked from the package's tilolang:
//!
//! - **ops**, `engine.call("count", input)` in an action: text in, text out (JSON by convention),
//!   recorded with the action's run so it replays the same;
//! - **views**, `engine.view("board", input, actions: [increment(c)])` in a view: a tree of
//!   Tilo's own components ([`ui`]), drawn by the app window like every view. A control runs one
//!   of the actions the view handed it, by the action's name ([`ui::Node::on`]), so every change
//!   is the package's typed action, with history, undo and permissions.
//!
//! ```
//! use tilolang_rust::{Package, ui};
//!
//! struct Hello;
//!
//! impl Package for Hello {
//!     fn call(&self, op: &str, input: &str) -> Result<String, String> {
//!         match op {
//!             "shout" => Ok(input.to_uppercase()),
//!             _ => Err(format!("`{op}` is no op of this package")),
//!         }
//!     }
//!
//!     fn view(&self, name: &str, input: &str) -> Result<ui::Node, String> {
//!         match name {
//!             "board" => Ok(ui::stack()
//!                 .child(ui::text(input).prop("role", "title"))
//!                 .child(ui::button("Add one").on("press", "increment"))),
//!             _ => Err(format!("`{name}` is no view of this package")),
//!         }
//!     }
//! }
//!
//! tilolang_rust::export!(Hello);
//! ```

pub mod ui;

#[doc(hidden)]
pub mod guest;

/// The version of the interface between a package's module and the runtime that runs it: what
/// the exported `tilolang_rust_abi` answers. A runtime refuses a module built for another.
pub const ABI: u32 = 1;

/// What a package's Rust answers.
pub trait Package: Sync {
    /// The op `op`, asked with `input` by `engine.call(op, input)`: its answer, or the words of a
    /// refusal the action reads.
    ///
    /// # Errors
    ///
    /// An op this package does not answer, or an input it does not accept.
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        let _ = input;
        Err(format!("`{op}` is no op of this package"))
    }

    /// The view `name`, drawn from `input` by `engine.view(name, input, actions: [...])`.
    ///
    /// # Errors
    ///
    /// A view this package does not draw, or an input it does not accept: the window says so in
    /// the view's place.
    fn view(&self, name: &str, input: &str) -> Result<ui::Node, String> {
        let _ = input;
        Err(format!("`{name}` is no view of this package"))
    }
}

/// Export `package` (a constant expression of a type that implements [`Package`]) as the
/// package's Rust: the buffer, the call and the interface version the runtime reads.
#[macro_export]
macro_rules! export {
    ($package:expr) => {
        #[allow(unsafe_code, reason = "an export's symbol name is its interface")]
        #[unsafe(no_mangle)]
        pub extern "C" fn tilolang_rust_abi() -> u32 {
            $crate::ABI
        }

        #[allow(unsafe_code, reason = "an export's symbol name is its interface")]
        #[unsafe(no_mangle)]
        pub extern "C" fn tilolang_rust_buffer(len: u32) -> u32 {
            $crate::guest::buffer(len)
        }

        #[allow(unsafe_code, reason = "an export's symbol name is its interface")]
        #[unsafe(no_mangle)]
        pub extern "C" fn tilolang_rust_call(len: u32) -> u64 {
            $crate::guest::call(&$package, len)
        }
    };
}
