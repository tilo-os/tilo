//! A spare window process: the session keeps a few per workspace ready before any tilolang app's
//! window is asked for, so opening one starts no process and makes no window.
//!
//! It is started for no app. It holds no package, no app data and no app identity: the launcher
//! hands it the runtimes, the fonts, its workspace's render service, the filtered accessibility bus
//! and its link (`launcher::run::tilolang_window`). The session sends the Wayland connection it
//! made for it ([`ToProcess::Display`]); the process connects, prepares everything a window
//! needs and makes its window, which the compositor shows nowhere while the connection is no
//! app's, and waits on its link. When a tilolang app's window is asked for, the session binds it to
//! that app and workspace ([`ToProcess::Bind`]): the window is from then on the app's, takes the
//! place of the instance the app's tilolang process runs, and draws it. A bound process serves only
//! that app in that workspace, as the link of a launch of it would: later windows of the app there
//! open in it, and no other app's.
//!
//! What the compositor shows of the process's windows is what the session bound its connection
//! to, never what the process says it is.
//!
//! Where no Tilo session runs (a person's own desktop, GNOME), the device's daemon starts and
//! binds the spare the same way, on the person's Wayland display, with no shell beside it.

use std::os::fd::IntoRawFd as _;
use std::os::unix::fs::FileExt as _;

use runtime_portal::process_link::{Binding, Descriptor, Packet as _, ToProcess};

/// Install the services that apply to the entire window once the session has bound it.
fn install_window_services(
    app: &str,
    chooser: Option<Descriptor>,
    content: Option<Descriptor>,
    clipboard: Option<Descriptor>,
) {
    // A bound spare serves exactly one app in one workspace for its lifetime.
    ui_core::content::bind_window_store(crate::store_of(content));
    if let Some(chooser) = crate::chooser_of(chooser) {
        super::hosted::bind_page_picker(super::hosted::SessionPicker(std::sync::Arc::clone(
            &chooser,
        )));
        tilo_process_services::process::install_default(
            tilo_process_services::process::current().with_files(chooser),
        );
    }
    // Browser only borrows its launcher connection for an explicit user shortcut.
    // A window without a session connection must refuse a cut without deleting text.
    let clipboard = if app == tilo_app_id::apps::BROWSER {
        None
    } else {
        crate::clipboard_of(clipboard)
    };
    let backend = clipboard.map_or_else(tilo_clipboard::unavailable, |connection| {
        std::sync::Arc::new(tilo_clipboard::service::ServiceClipboard::over(connection))
    });
    tilo_process_services::process::install_default(
        tilo_process_services::process::current().with_clipboard(backend),
    );
}

/// Run the spare the session started, on the link the launcher handed it: wait for its display,
/// prepare, wait for the app it is bound to, and run that app's windows.
pub fn run() -> std::process::ExitCode {
    let Some(link) = runtime_portal::process_link::take() else {
        eprintln!("tilolang: a spare window was handed no link");
        return std::process::ExitCode::from(2);
    };
    let wayland = match ToProcess::receive(&link) {
        Ok(Some(ToProcess::Display { wayland })) => wayland,
        // The session let it go before it drew anything.
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Ok(Some(other)) => {
            eprintln!("tilolang: a spare window was sent {other:?} before its display");
            return std::process::ExitCode::from(2);
        }
        Err(error) => {
            eprintln!("tilolang: a spare window's link: {error}");
            return std::process::ExitCode::from(2);
        }
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "the spare's display connection arrives on its link after it starts, before any \
                  thread does: this is the process's launcher environment, which the Wayland \
                  client reads"
    )]
    // SAFETY: no thread has started yet. The Wayland client takes the descriptor this names as its
    // connection, and owns it from there.
    unsafe {
        std::env::set_var("WAYLAND_SOCKET", wayland.into_raw_fd().to_string());
    }
    // The platform's published resources — this device's journal, its disks, its sound, Settings
    // and the workspace's models — are read from the session's services over the connection the
    // window's instance joins: installed before a window runs, or every root a view reads
    // answers the type's defaults and says the device publishes nothing.
    crate::session_readings::install();
    ui::launch::warm_window_process();
    // A spare says what it costs where it waits: its own resident memory, which no other account
    // can read off it. Written to its stderr, which the session keeps in its log.
    eprintln!(
        "tilo::launch_latency: a spare window is ready rss_kib={}",
        resident_kib().unwrap_or_default()
    );
    let Bind {
        binding,
        module,
        shell_ui,
        surface,
        chooser,
        content,
        clipboard,
    } = match bound(&link) {
        Ok(Some(bound)) => bound,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tilolang: a spare window: {error}");
            return std::process::ExitCode::from(2);
        }
    };
    let Binding {
        app,
        surface_hash,
        window,
        ..
    } = *binding;
    // Where a bound window's time goes, said on the launch timing's own line: the module read,
    // the surface's registration, the bind, and the window's connection, before its first frame.
    let bound_at = std::time::Instant::now();
    let bound_epoch_us = tilo_clock::unix_now_ns() / 1_000;
    let bound = match read_module(&app, module) {
        Ok(bound) => bound,
        Err(error) => {
            eprintln!("tilolang: {app}'s module: {error}");
            return std::process::ExitCode::from(2);
        }
    };
    let module_took = bound_at.elapsed();
    let surface_at = std::time::Instant::now();
    if let (Some(surface), Some(hash)) = (surface, surface_hash.as_deref())
        && let Err(error) = register_surface(&app, surface, hash)
    {
        eprintln!("tilolang: {app}'s surface: {error}");
        return std::process::ExitCode::from(2);
    }
    let surface_took = surface_at.elapsed();
    let bind_at = std::time::Instant::now();
    if let Err(error) = super::bind(bound, window.instance) {
        eprintln!("tilolang: {error}");
        return std::process::ExitCode::from(2);
    }
    let bind_took = bind_at.elapsed();
    install_window_services(&app, chooser, content, clipboard);
    // A window bound with no shell beside it is one the daemon opened on a desktop that is not
    // Tilo's: no compositor of ours says when its first frame was shown, so it says so itself.
    if shell_ui.is_none() {
        tilo_startup_metrics::presents_itself(&app);
    }
    let adopt_at = std::time::Instant::now();
    ui::window_link::adopt(link, window, shell_ui);
    let adopt_took = adopt_at.elapsed();
    eprintln!(
        "tilo::launch_latency: a spare window took its app app={app} module_us={} \
         surface_us={} bind_us={} adopt_us={}",
        module_took.as_micros(),
        surface_took.as_micros(),
        bind_took.as_micros(),
        adopt_took.as_micros()
    );
    // Said with the window's first view: the process has no log until its window runs.
    let _ = TOOK.set(Took {
        bound_epoch_us,
        module_us: module_took.as_micros() as u64,
        surface_us: surface_took.as_micros() as u64,
        bind_us: bind_took.as_micros() as u64,
        adopt_us: adopt_took.as_micros() as u64,
    });
    ui::launch::run_or_exit(&super::launch_spec());
    std::process::ExitCode::SUCCESS
}

/// The resident memory of this process in KiB, as the kernel counts it: what a spare costs while
/// it waits. Read through `/proc/self`, which names this process in whatever process namespace
/// the sandbox mounted its `/proc` from: its own id is another process's there, or none.
fn resident_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        let kib = line.strip_prefix("VmRSS:")?.split_whitespace().next()?;
        tilo_failure::ignored!("a status line that is no number", kib.parse().ok())
    })
}

/// Where a bound window's time went before its window ran: when it was bound, on the device's
/// clock, and what reading its module, registering its surface, binding and adopting its first
/// window's connections took.
#[derive(Clone, Copy, Debug)]
pub struct Took {
    pub bound_epoch_us: u64,
    pub module_us: u64,
    pub surface_us: u64,
    pub bind_us: u64,
    pub adopt_us: u64,
}

static TOOK: std::sync::OnceLock<Took> = std::sync::OnceLock::new();

/// What this spare's bind took, once it was bound.
#[must_use]
pub fn took() -> Option<Took> {
    TOOK.get().copied()
}

/// What the session bound the spare to: the app, its module and its first window's connections.
struct Bind {
    binding: Box<Binding>,
    module: Descriptor,
    shell_ui: Option<Descriptor>,
    surface: Option<Descriptor>,
    chooser: Option<Descriptor>,
    content: Option<Descriptor>,
    clipboard: Option<Descriptor>,
}

/// What the session bound the spare to, with its first window's connections: the patch
/// connection that came before it is kept for the window. `None` when the session let the spare
/// go unbound.
fn bound(link: &Descriptor) -> Result<Option<Bind>, String> {
    loop {
        match ToProcess::receive(link).map_err(|error| format!("its link: {error}"))? {
            None => return Ok(None),
            Some(ToProcess::Patch {
                instance,
                patch,
                presses,
            }) => {
                ui::window_link::patch_arrived(instance, patch, presses);
            }
            Some(ToProcess::Bind {
                binding,
                module,
                shell_ui,
                surface,
                chooser,
                content,
                clipboard,
            }) => {
                return Ok(Some(Bind {
                    binding,
                    module,
                    shell_ui,
                    surface,
                    chooser,
                    content,
                    clipboard,
                }));
            }
            Some(other) => return Err(format!("it was sent {other:?} before it was bound")),
        }
    }
}

/// Register the surface `app` publishes, read from `surface`, which hashes to `hash`.
fn register_surface(app: &str, surface: Descriptor, hash: &str) -> Result<(), String> {
    let bytes = read_whole(surface).map_err(|error| error.to_string())?;
    ui::app_surface::register_named(app, &bytes, hash)
}

/// What the windows of `app` show of it, read from its module as its signed package ships it:
/// its name, its icon and its translations, as a window of its installed package reads them.
fn read_module(app: &str, module: Descriptor) -> Result<super::Bound, String> {
    let wasm = read_whole(module).map_err(|error| error.to_string())?;
    let meta = tilolang_tilo::tilolang::PackageMeta::from_wasm(&wasm)
        .ok_or("it is not a tilolang module")?;
    if meta.app != app {
        return Err(format!("it is the module of {}", meta.app));
    }
    Ok(super::Bound {
        app: meta.app,
        title: meta.title,
        icon: meta.icon,
        catalogues: tilolang_tilo::tilolang::meta::locales_from_wasm(&wasm),
    })
}

/// The whole of the sealed file `fd`, read at its offsets: the session hands each spare a copy
/// of the same file, whose shared position no read moves.
fn read_whole(fd: Descriptor) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::from(fd);
    let len = usize::try_from(file.metadata()?.len()).map_err(std::io::Error::other)?;
    let mut bytes = vec![0; len];
    file.read_exact_at(&mut bytes, 0)?;
    Ok(bytes)
}
