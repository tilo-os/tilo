//! Libraries this process opens at run time: code beside the runtime that only some processes
//! need, reached through one exported entry whose type the caller defines.

use std::fmt;

/// Why a library's entry could not be reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The loader could not open the library (it is missing from the
    /// runtime bundle, or does not link against this runtime).
    Open { library: String, reason: String },
    /// The library has no such entry.
    Missing { library: String, symbol: String },
    /// The library needs a toolkit library this device does not carry (a media library, say):
    /// what it would load on its first use is not here.
    Toolkit { library: String, missing: String },
    /// This target opens no libraries at run time.
    Unsupported,
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open { library, reason } => write!(formatter, "opening {library}: {reason}"),
            Self::Missing { library, symbol } => write!(formatter, "{library} has no {symbol}"),
            Self::Toolkit { library, missing } => {
                write!(
                    formatter,
                    "{library} needs {missing}, which this device does not carry"
                )
            }
            Self::Unsupported => formatter.write_str("this target loads no libraries"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The entry `symbol` of library `library` (its file name, as the dynamic loader finds it),
/// opening the library the first time. A library opened here is never closed: what it hands out
/// lives as long as the process.
///
/// # Errors
///
/// [`LoadError`] when the library does not open or lacks the entry, and for
/// a `T` that is not the size of a function pointer.
///
/// # Safety
///
/// `T` must be the type of the function `symbol` names: a `fn` pointer type,
/// spelled from the same definition the library's entry is checked against,
/// in a library built with this runtime.
pub unsafe fn entry<T: Copy>(library: &str, symbol: &str) -> Result<T, LoadError> {
    let address = imp::open(library, symbol)?;
    if size_of::<T>() != size_of::<*const ()>() {
        return Err(LoadError::Missing {
            library: library.to_owned(),
            symbol: format!("{symbol} as a {}-byte entry", size_of::<T>()),
        });
    }
    // SAFETY: the caller guarantees `T` is the entry's function pointer
    // type, which has the size checked above; `address` is that function.
    Ok(unsafe { std::mem::transmute_copy::<*const (), T>(&address) })
}

/// The toolkit library `library` would load on its first use and cannot, when it names one: the
/// runtime dylib answers [`LAZY_PROBE`] with the first of its lazily loaded libraries that this
/// device does not carry, so a process asks before it calls in instead of dying on the first use.
/// A library that does not link the runtime dylib has no such question and answers `None`.
///
/// # Errors
///
/// [`LoadError::Open`] when the library itself does not open.
///
/// # Safety
///
/// The library must be one this runtime opens: its [`LAZY_PROBE`] answer is this build's.
pub unsafe fn missing_toolkit(library: &str) -> Result<Option<String>, LoadError> {
    imp::missing_toolkit(library)
}

/// The entry the runtime dylib exports for [`missing_toolkit`].
pub const LAZY_PROBE: &str = "tilo_lazy_probe";

#[cfg(unix)]
mod imp {
    use std::ffi::{CStr, CString, c_void};
    use std::sync::{Mutex, PoisonError};

    use super::LoadError;

    /// An open library. Never closed: the process uses what it handed out.
    struct Handle(*mut c_void);

    // SAFETY: a `dlopen` handle may be used from any thread.
    unsafe impl Send for Handle {}

    static OPEN: Mutex<Vec<(String, Handle)>> = Mutex::new(Vec::new());

    pub(super) fn open(library: &str, symbol: &str) -> Result<*const (), LoadError> {
        let symbol_name = CString::new(symbol).map_err(|_| LoadError::Missing {
            library: library.to_owned(),
            symbol: symbol.to_owned(),
        })?;
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let handle = if let Some((_, handle)) = open.iter().find(|(name, _)| name == library) {
            handle.0
        } else {
            let name = CString::new(library).map_err(|_| LoadError::Open {
                library: library.to_owned(),
                reason: "the name holds a nul".to_owned(),
            })?;
            // SAFETY: `name` is a C string. Local symbols: the engine's
            // own crates bind inside it (it links with -Bsymbolic), and
            // nothing later resolves against them by accident.
            let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                return Err(LoadError::Open {
                    library: library.to_owned(),
                    reason: last_error(),
                });
            }
            open.push((library.to_owned(), Handle(handle)));
            handle
        };
        drop(open);
        // SAFETY: `handle` is an open library (never closed) and
        // `symbol_name` a C string.
        let address = unsafe { libc::dlsym(handle, symbol_name.as_ptr()) };
        if address.is_null() {
            return Err(LoadError::Missing {
                library: library.to_owned(),
                symbol: symbol.to_owned(),
            });
        }
        Ok(address.cast_const().cast::<()>())
    }

    pub(super) fn missing_toolkit(library: &str) -> Result<Option<String>, LoadError> {
        let probe = CString::new(super::LAZY_PROBE).map_err(|_| LoadError::Missing {
            library: library.to_owned(),
            symbol: super::LAZY_PROBE.to_owned(),
        })?;
        let name = CString::new(library).map_err(|_| LoadError::Open {
            library: library.to_owned(),
            reason: "the name holds a nul".to_owned(),
        })?;
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let handle = if let Some((_, handle)) = open.iter().find(|(opened, _)| opened == library) {
            handle.0
        } else {
            // SAFETY: `name` is a C string. Local symbols, as `open` above.
            let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                return Err(LoadError::Open {
                    library: library.to_owned(),
                    reason: last_error(),
                });
            }
            open.push((library.to_owned(), Handle(handle)));
            handle
        };
        drop(open);
        // SAFETY: `handle` is an open library (never closed), `probe` a C string; the symbol's
        // type is the runtime dylib's exported one, which this build defines.
        let address = unsafe { libc::dlsym(handle, probe.as_ptr()) };
        if address.is_null() {
            return Ok(None);
        }
        let address = address.cast_const().cast::<()>();
        let ask: unsafe extern "C" fn() -> *const std::ffi::c_char =
            unsafe { std::mem::transmute_copy::<*const (), _>(&address) };
        // SAFETY: `ask` is the probe the runtime dylib exports: it answers a static C string, or
        // a null pointer when every library it needs is here.
        let missing = unsafe { ask() };
        if missing.is_null() {
            return Ok(None);
        }
        // SAFETY: non-null, nul-terminated, and static in the runtime dylib.
        let missing = unsafe { CStr::from_ptr(missing) }
            .to_string_lossy()
            .into_owned();
        Ok(Some(missing))
    }

    fn last_error() -> String {
        // SAFETY: dlerror returns null or a C string valid until the next
        // dl* call on this thread, copied out at once.
        let error = unsafe { libc::dlerror() };
        if error.is_null() {
            return "unknown error".to_owned();
        }
        // SAFETY: non-null, nul-terminated, see above.
        unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned()
    }
}

#[cfg(not(unix))]
mod imp {
    use super::LoadError;

    pub(super) fn open(_library: &str, _symbol: &str) -> Result<*const (), LoadError> {
        Err(LoadError::Unsupported)
    }

    pub(super) fn missing_toolkit(_library: &str) -> Result<Option<String>, LoadError> {
        Err(LoadError::Unsupported)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_missing_library_or_entry_is_an_error_not_a_crash() {
        // SAFETY: nothing is called through the result.
        let missing = unsafe { entry::<fn()>("libtilo_no_such_engine.so", "tilo_no_such_entry") };
        assert!(
            matches!(missing, Err(LoadError::Open { ref library, .. }) if library == "libtilo_no_such_engine.so"),
            "{missing:?}"
        );
        // SAFETY: as above.
        let absent = unsafe { entry::<fn()>("libc.so.6", "tilo_no_such_entry") };
        assert!(
            matches!(absent, Err(LoadError::Missing { .. })),
            "{absent:?}"
        );
        // A real function of it is found, opened once however often asked.
        for _ in 0..2 {
            // SAFETY: `getpid` has this C signature.
            let getpid =
                unsafe { entry::<unsafe extern "C" fn() -> libc::pid_t>("libc.so.6", "getpid") }
                    .expect("libc has getpid");
            // SAFETY: getpid has no preconditions.
            assert_eq!(
                unsafe { getpid() },
                i32::try_from(std::process::id()).unwrap()
            );
        }
    }
}
