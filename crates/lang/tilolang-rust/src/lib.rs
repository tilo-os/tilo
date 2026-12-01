//! The Rust a tilolang package carries.
//!
//! A package names its crate in its `app` header (`app com.example.hello "Hello" (rust:
//! "rust")`). `tilolang build` compiles the crate to `wasm32-unknown-unknown` and carries the
//! module in the package's own, so it is signed, installed and run with the package on every
//! platform Tilo runs on. The runtime runs it in the package's wasm sandbox and links it nothing:
//! it has no clock, files, network or store, and computes only from what the package's tilolang
//! hands it.
//!
//! A package declares in Rust what it has, in one module marked [`package`]:
//!
//! - **resource types**, `#[resource]` on a struct (`#[resource(root)]` for the app's root): a
//!   `type` of the package, stored, synced and versioned by the system as every type is;
//! - **actions**, `#[action(...)]` on a function of its resources (`&T` read, `&mut T` written)
//!   and its arguments: an action of the package, with a tilolang action's contract exactly. Its
//!   role and options are tilolang's (`#[action(primary, icon = plus, did = "added one")]`), and
//!   so are its history, undo, grants, presses and agents' calls. A function answering
//!   `Result<(), String>` refuses with the error, and nothing it changed is written;
//! - **ops**, `#[op]` on `fn(&str) -> Result<String, String>`: `engine.call(op, input)` in the
//!   package's tilolang, answered with text, recorded with the action's run so it replays the same;
//! - **views**, `#[view]` on a function of the resources it shows (`&Viewed<T>`), drawing a tree
//!   of Tilo's own components ([`ui`]): a view of the package, drawn by the app window like every
//!   view and drawn again when what it shows changes. Its controls run the package's actions on
//!   those resources (`run::increment(t)`, a builder the macro writes for each action) and are
//!   bound to their fields (`t.bind(Tally::COUNT)`, a constant it writes for each field), and the
//!   words it says (`say("Add one")`) are the package's messages, read in the person's language.
//!
//! `tilolang build` reads what the module declares from the module itself and writes it beside the
//! package's sources as tilolang (`rust.tl` for the crate in `rust/`), so the package's tilolang
//! and its agents see the Rust's types and actions as the package's own. An action's run asks the
//! crate with its resources' fields and arguments; the crate answers the fields it changed, and the
//! package's tilolang writes them as it writes every change: a text spliced, a counter added to.
//!
//! ```
//! #[tilolang_rust::package]
//! mod tally {
//!     use tilolang_rust::ui::{self, Viewed, say};
//!
//!     /// A count several people bump at once.
//!     #[resource(root)]
//!     pub struct Tally {
//!         /// The current count.
//!         #[field(merge = counter)]
//!         pub count: i64,
//!     }
//!
//!     /// Add one to the count.
//!     #[action(primary, icon = plus, did = "added one")]
//!     pub fn increment(t: &mut Tally) {
//!         t.count += 1;
//!     }
//!
//!     /// Set the count back, when there is one.
//!     #[action(destructive, icon = rotate_ccw)]
//!     pub fn reset(t: &mut Tally) -> Result<(), String> {
//!         if t.count == 0 {
//!             return Err("there is nothing to reset".to_owned());
//!         }
//!         t.count = 0;
//!         Ok(())
//!     }
//!
//!     /// The count, shouted.
//!     #[op]
//!     pub fn shout(input: &str) -> Result<String, String> {
//!         Ok(input.to_uppercase())
//!     }
//!
//!     /// The count, large, and a button that adds one.
//!     #[view]
//!     pub fn board(t: &Viewed<Tally>) -> ui::Node {
//!         ui::stack()
//!             .child(ui::Text::new(t.count.to_string()).role(ui::TextRole::Display))
//!             .child(ui::Button::new(say("Add one")).on_press(run::increment(t)))
//!     }
//! }
//!
//! use tilolang_rust::Package as _;
//! let changed = tally::Answers.call("increment", "[[41]]").unwrap();
//! assert_eq!(changed, r#"{"t.count":"42"}"#);
//! assert!(tally::Answers.call("reset", "[[0]]").is_err());
//! ```

pub mod ui;

#[doc(hidden)]
pub mod binding;

pub use tilolang_rust_macros::package;

/// The JSON a node is, and an action's call reads and answers.
pub use serde_json;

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

    /// The view `name`, drawn from `input`, the fields of the resources it shows, by
    /// `engine.view(name, input, places: [...])`, which `tilolang build` writes for it.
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
