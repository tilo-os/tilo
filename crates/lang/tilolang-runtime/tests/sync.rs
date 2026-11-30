//! Two devices of one workspace converge after a sync.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{Patch, Value};

    fn pair(
        packages: &[(Vec<u8>, tilolang_runtime::Meta)],
    ) -> (
        Peer,
        Peer,
        tilolang_runtime::Runtime,
        tilolang_runtime::Runtime,
    ) {
        let (a, b) = (Peer::new(), Peer::new());
        let (ra, rb) = (replica(&a.store, packages), replica(&b.store, packages));
        (a, b, ra, rb)
    }
}
