//! Settings for launches: what this device starts before anything asks for it.

use crate::Key;

/// Whether this device keeps a spare tilolang process ready in each workspace, so opening an app
/// claims a process that already entered its sandbox. A device where one costs too much turns it
/// off.
pub const SPARE_PROCESSES: Key<bool> = Key::new("launch", "spare_processes", || true);
