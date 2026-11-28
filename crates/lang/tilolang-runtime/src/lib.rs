//! The wasm host for tilolang apps.
//!
//! The pieces, in the order a call meets them:
//!
//! * [`engine`]: compiles and runs wasm; the only module that names wasmi (or wasmtime).
//! * [`handles`] and [`abi`]: the handle table and the `"tl"` import table.
//! * `core` and its `host_*`/`exec` parts: every import, the action transaction, the run
//!   journal and the view run.
//! * [`store`] and [`amstore`]: where resources live, and the Automerge reference store.
//! * [`authority`]: who may invoke what.
//! * [`view`] and [`view_instance`]: UI trees, the keyed diff and live views.
//! * [`runtime`]: the public API.

pub mod abi;
pub mod amstore;
pub mod authority;
pub mod blob;
pub mod canvas;
pub mod catalogue;
pub mod changes;
pub mod clipboard;
mod colls;
mod core;
pub mod cost;
pub mod delegate;
pub mod did;
pub mod document;
mod embed;
pub mod engine;
mod entry;
pub mod error;
mod exec;
pub mod export;
pub mod files;
pub mod fonts;
pub mod foreign;
pub mod handles;
pub mod held;
mod host_blob;
mod host_canvas;
mod host_clipboard;
mod host_files;
mod host_fonts;
mod host_pdf;
mod host_res;
mod host_rich;
mod host_ui;
mod host_values;
pub mod host_work;
pub mod ids;
pub mod image;
mod json;
mod live;
mod marks;
pub mod members;
pub mod meta;
pub mod notice;
pub mod notify;
mod num;
pub mod origin;
pub mod page;
pub mod paging;
pub mod pdf;
pub mod place;
pub mod platform;
mod presentation;
pub mod program;
pub mod project;
pub mod published;
pub mod query;
mod query_host;
mod query_imports;
mod random;
pub mod reads;
pub mod recurrence;
pub mod registry;
mod render;
pub mod rich;
pub mod run;
pub mod runtime;
pub mod rust_views;
pub mod seen;
mod settle;
mod sheet;
pub mod space;
pub mod staging;
pub mod step_jobs;
pub mod store;
mod surfaces;
pub mod textdiff;
mod time;
pub mod unavailable;
pub mod value;
pub mod view;
pub mod view_instance;
pub mod view_state;
pub mod web;
pub mod words;
mod work_calls;
mod written;

pub use amstore::AmStore;
pub use authority::{ActionInfo, Authority, Decision};
pub use blob::{BlobHost, FileRequest, FileValue, SaveRequest};
pub use canvas::CanvasHost;
pub use catalogue::{Signature, SignatureKind, catalogue};
pub use core::{Delivery, ModelHost, NameHost, OutsideSink, ShownHost};
pub use cost::{Costs, Reads, Unit, UnitCost, UnitKind, assert_costs};
pub use engine::{
    DEFAULT_LIMITS, EngineConfig, EngineKind, EngineLimits, EngineProfile, Translation, configure,
    configured,
};
pub use error::RuntimeError;
pub use exec::InvokeOutcome;
pub use ids::{Actor, ModuleHash, PackageId};
pub use live::LiveStats;
pub use marks::DOC_VERSIONS;
pub use meta::Meta;
pub use pdf::PdfHost;
pub use project::ProjectOptions;
pub use render::ViewTarget;
pub use run::{Journal, JournalEntry, Pending, RunOutcome};
pub use runtime::{
    BlockOutput, Bridged, CallInput, CallMember, Invoked, LineRun, MemorySink, Reading, Runtime,
    SettleReport,
};
pub use settle::{AgentBlock, InvocationEntry};
pub use space::Space;
pub use store::{
    ANY_FIELD, ChangeNote, ChangeSummary, FieldKey, Listing, ListingChange, PagedItems, Splice,
    Store, StoreError, moved_splices,
};
pub use unavailable::Unavailable;
pub use value::{ActionRef, CollRef, EnumValue, RecordInit, RefValue, ResourceRef, Value};
pub use view::{BindTarget, Binding, Patch, UiNode};
pub use view_instance::Held;
pub use view_instance::{CallStep, EditOutcome, UndoAsk, ViewEvent, ViewInstance};
pub use view_state::StateKey;
pub use words::{LoadedCatalogues, SourceWords, Words, WordsRole};
pub use written::WrittenViewInfo;
