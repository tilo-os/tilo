//! tilolang: the compiler for the Tilo app language.
//!
//! Source text goes in; a wasm module, its metadata and the updated ids lock come out. The compiler knows
//! nothing of Tilo: the runtime (`tilolang-runtime`) runs what it emits, and the platform crate
//! (`tilolang-tilo`) connects that to Tilo. The design is `docs/designs/app-language`; the grammar is
//! `grammar.md` next to this crate's README.
//!
//! The steps, in order: [`lexer`] and [`parser`] (text to the syntax tree, [`ast`]);
//! [`print`](mod@print) (the one canonical form back out); [`ids`] (a stable id per declaration);
//! `resolve` and `checker` (names, types, merge rules, lowered to the IR, [`ir`]); `effects` (each
//! action's class and what every declaration can reach); `codegen` (the wasm module, importing the host
//! functions of [`abi`]); [`meta`] (the metadata the runtime, the platform and agents read).

#![allow(
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::module_name_repetitions,
    clippy::similar_names,
    clippy::doc_markdown,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::format_push_string,
    clippy::single_match_else,
    reason = "a compiler over source text and wasm indices: offsets are bounded by the source length, \
              the wasm widths are fixed by the ABI, and every path that can fail on user input is a diagnostic"
)]

pub mod abi;
pub mod actions;
pub mod agent;
pub mod ast;
pub mod carried_native;
pub mod carried_rust;
mod checker;
pub mod cli;
mod codegen;
pub mod describe;
pub mod diag;
mod effects;
pub mod entry;
mod hash;
pub mod host;
pub mod identifier;
pub mod ids;
pub mod ir;
// The lexer lives in `tilolang-lex`, where the toolkit's editor reads it too.
pub use tilolang_lex::lexer;
// Days, moments and lengths of time as people type them are read once, in `tilo-formats`, where a
// window's own fields read them too.
pub use tilo_formats::{calendar, duration, natural};
pub mod connections;
pub mod messages;
pub mod meta;
pub mod origin;
mod package;
pub mod parser;
pub mod pred;
mod prims;
pub mod print;
pub mod resolve;
pub mod search;
pub mod source;
pub mod stdlib;
pub mod text;
pub mod toolkit;
pub mod types;
pub mod written;

pub use actions::{ACTIONS_APP, actions_meta};
pub use checker::{RESOURCE_TYPE_NAME, resource_key};
pub use diag::{Diagnostic, Span, diagnostics_json, did_you_mean_about};
pub use hash::sha256_hex;
pub use host::{
    HOST_APP, INVOCATION_NAME, INVOCATION_TYPE, JOB_STATE_TYPE, JOB_TYPE, LINK_HOW_TYPE,
    NOTICE_ACTIONS, NOTICE_BODY, NOTICE_DEVICE, NOTICE_OPENS, NOTICE_SEEN, NOTICE_TITLE, NOTICE_TO,
    NOTICE_TYPE, RESULT_ERR, RESULT_ERROR, RESULT_OK, RESULT_TYPE, RESULT_VALUE, host_meta,
    is_invocation_type,
};
pub use ids::{Entropy, IdsError, IdsLock, OsEntropy, SeededEntropy};
pub use meta::{PERSONAL_RESOURCE_TYPE, PackageMeta, custom_section};
pub use package::{
    Binding, BlockKind, Compiled, CompiledBlock, CompiledProgram, FileSyntax, PROGRAM_APP_PREFIX,
    check, check_package, check_package_meta, compile_block, compile_block_for, compile_package,
    compile_package_source, compile_package_source_for, compile_package_source_with,
    compile_package_with, compile_program, compile_program_reading, parse, parse_package,
    parse_package_files,
};
pub use print::{print_file, print_module};
pub use source::{PackageSource, SourceFile};
pub use written::{CompiledView, WRITTEN_VIEW_APP_PREFIX, compile_view_definition};

/// `a.b.c` as `"a.b.c"` when the expression is a dotted path.
pub(crate) fn check_path(e: &ast::Expr) -> Option<String> {
    match &e.kind {
        ast::ExprKind::Ident(n) => Some(n.clone()),
        ast::ExprKind::Field { base, name } => Some(format!("{}.{}", check_path(base)?, name.name)),
        _ => None,
    }
}
