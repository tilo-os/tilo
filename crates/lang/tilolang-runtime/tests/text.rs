//! A bound text field: edits are attributed changes, spliced into the CRDT text.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{EditOutcome, InvokeOutcome, Patch, Value};

    fn world() -> (World, tilolang_runtime::ResourceRef) {
        let w = World::new();
        w.rt.load_package(&note_wasm(), note_meta()).unwrap();
        let n = w.rt.create("Note").unwrap();
        (w, n)
    }
}
