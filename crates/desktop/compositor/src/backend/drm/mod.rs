//! A bare TTY: KMS outputs, libinput devices, a libseat session.
//!
//! The session (logind or seatd) hands out the device descriptors and pauses
//! everything on a VT switch. Each connected connector of every GPU on the
//! seat becomes an output driven by smithay's `DrmCompositor`: planes,
//! direct scanout of client buffers and the cursor plane where the hardware
//! has them, GLES composition of the rest, one frame per vertical blank.
//! The primary GPU renders every output; a frame for another GPU's display
//! is copied over to it (smithay's `GpuManager`).
//! libinput's events become [`InputEvent`]s. Decisions that need no hardware
//! live in [`devices`] and [`seat_diag`], where they are tested.

pub mod access_keys;
mod color;
pub mod devices;
mod hdr_layers;
pub mod input_config;
mod input_source;
mod libinput;
mod phase;
pub mod seat_diag;
pub mod tablet;
mod topology;
mod touch_map;
mod wake_check;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use smithay::backend::allocator::Fourcc;
use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice};
use smithay::backend::drm::compositor::{FrameError, FrameFlags};
use smithay::backend::drm::exporter::gbm::GbmFramebufferExporter;
use smithay::backend::drm::output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements};
use smithay::backend::drm::{
    DrmDevice, DrmDeviceFd, DrmError, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode, NodeType,
    VrrSupport,
};
use smithay::backend::egl::{EGLContext, EGLDevice, EGLDisplay};
use smithay::backend::libinput::LibinputSessionInterface;
use smithay::backend::allocator::Format as DrmFormat;
use smithay::backend::allocator::format::FormatSet;
use smithay::backend::renderer::{ImportDma as _, ImportMemWl as _};
use smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags;
use smithay::wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder};
use smithay::backend::renderer::element::{RenderElement, RenderElementStates};
use smithay::backend::renderer::gles::{Capability, GlesRenderer};
use smithay::backend::renderer::multigpu::gbm::GbmGlesBackend;
use smithay::backend::renderer::multigpu::{GpuManager, MultiRenderer};
use smithay::backend::session::libseat::{LibSeatSession, LibSeatSessionNotifier};
use smithay::backend::session::{Event as SessionEvent, Session as _};
use smithay::backend::udev::{self, UdevBackend, UdevEvent};
use smithay::output::{Mode as OutputMode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use smithay::reexports::drm::control::{
    Device as _, Mode as DrmMode, ModeFlags, ModeTypeFlags, connector, crtc, property,
};
use smithay::reexports::input::Libinput as LibinputContext;
use smithay::reexports::rustix::fs::OFlags;
use smithay::utils::{DeviceFd, Point, Transform};
use settings_store::hardware::{AdaptiveSyncUnavailable, HdrUnavailable};
use tilo_color_pipeline::hdr_display::HdrDisplayInfo;
use tilo_color_pipeline::hdr_surface::{HdrLayer, HdrLayerRecording};

use super::{Backend, BackendError, failed};
use crate::output::{
    ModeRequest, OutputChange, apply_placement, find_mode, logical_width, refresh_interval,
};
use crate::pacing::Pacing;
use crate::present::{Presentation, Shown};
use crate::render::{BACKGROUND, OutputRenderElement, output_elements};
use crate::state::State;
use crate::{Error, LoopData};
use devices::{ModeInfo, select_mode};
use phase::{FrameCost, PhaseWindow};
use tilo_session_surface::surface::{BackdropImage, BackdropRequest};
use wake_check::{LitState, WakeCheck, WakeStage, WakeVerdict};

pub use crate::config::DisplayConfig;

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
/// What a queued frame carries to its vertical blank: its clients' presentation feedback.
type Queued = Option<Presentation>;
type Manager = DrmOutputManager<Allocator, Exporter, Queued, DrmDeviceFd>;
type Surface = DrmOutput<Allocator, Exporter, Queued, DrmDeviceFd>;
type Api = GbmGlesBackend<GlesRenderer, DrmDeviceFd>;
/// One GLES renderer per GPU.
type Renderers = GpuManager<Api>;
/// The primary GPU's renderer, drawing for one GPU's output.
type Renderer<'a> = MultiRenderer<'a, 'a, Api, Api>;

/// One lit output.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a display fact of its own — queued, dark, off owed, built in, HDR-capable — not one state"
)]
struct Lit {
    output: Output,
    connector: connector::Handle,
    /// The modes the connector advertised when it was lit.
    modes: Vec<DrmMode>,
    surface: Surface,
    /// A frame is queued and its vertical blank has not come yet.
    queued: bool,
    /// The panel is switched off (its CRTC inactive); nothing is drawn.
    dark: bool,
    /// The CRTC was asked to switch off while the commit before it was still in flight: it is
    /// switched off on a later pass.
    off_owed: bool,
    /// A panel built into the machine (eDP, LVDS, DSI): its wake is lit only once its backlight is
    /// unblanked too.
    builtin: bool,
    /// The wake this output is in, until it is judged and its first frame shown.
    wake: Option<Wake>,
    /// When the last frame was queued.
    queued_at: Instant,
    vrr: Vrr,
    /// Why adaptive sync cannot be engaged here, when it cannot.
    vrr_unavailable: Option<AdaptiveSyncUnavailable>,
    /// Whether the display's EDID asks for HDR, and why HDR cannot be driven here when it does.
    sink_hdr: bool,
    hdr_unavailable: Option<HdrUnavailable>,
    /// What the display's EDID says of its colour; `None` when it says nothing, which is an SDR
    /// panel.
    hdr_display: Option<HdrDisplayInfo>,
    color: LitColor,
    /// What clients on this output are told to allocate, when its planes can show their buffers
    /// directly.
    feedback: Option<ScanoutFeedback>,
    /// When the next frame may be drawn though nothing was queued.
    next_frame: Instant,
    interval: Duration,
    pacing: Pacing,
}

/// The dma-buf feedback for client surfaces on one output: the primary GPU's render formats, or,
/// for a surface whose buffer could go straight onto a plane, the planes' formats first.
struct ScanoutFeedback {
    render: DmabufFeedback,
    scanout: DmabufFeedback,
}

impl ScanoutFeedback {
    /// The feedback for `surface`'s planes on the primary GPU (`primary`,
    /// its card `card`). A display on another GPU gets none: a buffer the
    /// primary rendered goes through a copy there anyway.
    fn new(
        surface: &Surface,
        primary: DrmNode,
        card: DrmNode,
        render_formats: &FormatSet,
    ) -> Option<Self> {
        let plane_formats: Vec<_> = surface.with_compositor(|compositor| {
            let planes = compositor.surface();
            planes
                .plane_info()
                .formats
                .iter()
                .chain(
                    planes
                        .planes()
                        .overlay
                        .iter()
                        .flat_map(|plane| plane.formats.iter()),
                )
                .filter(|format| render_formats.contains(format))
                .copied()
                .collect()
        });
        let builder = DmabufFeedbackBuilder::new(primary.dev_id(), render_formats.iter().copied());
        let render = builder.clone().build().ok()?;
        let scanout = builder
            .add_preference_tranche(card.dev_id(), Some(TrancheFlags::Scanout), plane_formats)
            .build()
            .ok()?;
        Some(Self { render, scanout })
    }
}

/// An output's colour pass and HDR signal.
#[derive(Default)]
struct LitColor {
    pass: Option<color::ColorPass>,
    /// The connector signals HDR.
    hdr_on: bool,
    /// What was asked last and could not be done, so it is not retried every frame.
    refused: Option<color::Wanted>,
}

/// Variable refresh on one output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vrr {
    /// The connector cannot switch without a modeset, or the driver refused.
    Unable,
    Off,
    On,
}

/// One output's wake: its check, and whether it was judged lit and only the first frame is awaited.
struct Wake {
    check: WakeCheck,
    judged: bool,
}

/// How long a queued frame may wait for its vertical blank in a wake before the link to the display
/// counts as down.
const LINK_WAIT: Duration = Duration::from_secs(2);

/// Whether a crtc refused a call because the commit before it was still in flight, or the call was
/// interrupted: it is made again on a later pass and nothing failed. A crtc takes one commit at a
/// time, and a commit that sets a mode holds the crtc for as long as the driver's commit tail runs.
fn retry_later(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EBUSY | libc::EAGAIN | libc::EINTR | libc::EACCES | libc::EPERM)
    )
}

/// One GPU: its display device and outputs.
struct Gpu {
    node: DrmNode,
    /// Its render node, which names its renderer.
    render: DrmNode,
    /// The node clients allocate the buffers they hand this GPU on: its render node, or, for a
    /// display controller without one beside a separate GPU (a Rockchip board's display and its
    /// Mali), the render node of the GPU its renderer draws with. Named the display card instead,
    /// a client's GL finds no driver for it and draws in software.
    alloc: DrmNode,
    path: PathBuf,
    manager: Manager,
    outputs: HashMap<crtc::Handle, Lit>,
    token: RegistrationToken,
}

struct Inner {
    session: LibSeatSession,
    libinput: LibinputContext,
    /// The GPUs on the seat, by device number.
    gpus: HashMap<u64, Gpu>,
    renderers: Renderers,
    /// The render node of the GPU that renders every output.
    primary: Option<DrmNode>,
    config: DisplayConfig,
    active: bool,
    /// This run continues an in-place restart of the login's desktop
    /// ([`DisplayConfig::following_restart`]).
    following_restart: bool,
    /// The login's handover descriptor, when the wrapper opened one
    /// ([`DisplayConfig::restart_handover`]). Kept here, not read back from the configuration: the
    /// session replaces that with what settings say, which knows nothing of this run's start.
    restart_handover: Option<RawFd>,
    /// How this run says its first frame is on every display, until it has.
    handover: Option<Handover>,
    /// The last topology line written, so it is written when it changes.
    topology: String,
    /// This run's presented frames, summed for the interval summary the release's render
    /// check reads.
    phase: PhaseWindow,
}

/// What a desktop restarting in place hands to the run that follows: the descriptor the login's
/// wrapper opened, and the displays whose first frame of this run it still waits for. The run that
/// ended keeps the old picture alive until the byte goes out, because a framebuffer is freed with
/// the last descriptor of the device it was made on, and freeing one a plane still scans out
/// switches that plane off.
struct Handover {
    fd: RawFd,
    awaiting: HashSet<crtc::Handle>,
}

impl Handover {
    /// A frame of this run was shown on `crtc`: with every display showing one, the byte goes out.
    fn presented(&mut self, crtc: crtc::Handle) {
        if !self.awaiting.remove(&crtc) || !self.awaiting.is_empty() {
            return;
        }
        write_handover(self.fd);
    }

    /// Displays that are gone or dark owe no first frame any more.
    fn retain(&mut self, lit: impl Fn(crtc::Handle) -> bool) {
        self.awaiting.retain(|crtc| lit(*crtc));
        if self.awaiting.is_empty() {
            write_handover(self.fd);
        }
    }
}

/// Tell the run that kept the old picture that this one has put up a frame of its own.
fn write_handover(fd: RawFd) {
    // SAFETY: the descriptor is the wrapper's own, handed to this process as it started; it only
    // ever takes one byte per run, and a run that cannot write it leaves the keeper to its timeout.
    unsafe { libc::write(fd, b"1".as_ptr().cast(), 1) };
}

/// How long a keeper holds the old picture when the desktop that follows never says it has its own:
/// a run that cannot start must not freeze the display for the login either.
const KEEPER_WAIT_MS: libc::c_int = 60_000;

/// Whether a teardown leaves the displays showing what they show: only an in-place restart, and
/// only when the login's wrapper opened the descriptor that says the next run has replaced the
/// picture. Every other way a desktop ends takes the hardware down as before.
fn keeps_picture(restarting: bool, handover: Option<RawFd>) -> bool {
    restarting && handover.is_some()
}

/// Empty the handover of bytes an earlier run wrote, so a keeper only wakes for the desktop it
/// kept the picture for.
fn drain_handover(fd: RawFd) {
    let mut byte = 0u8;
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: the descriptor is the wrapper's; a byte is read into a live buffer, and nothing
        // is read once none waits.
        if unsafe { libc::poll(&raw mut poll, 1, 0) } <= 0 {
            break;
        }
        if unsafe { libc::read(fd, std::ptr::addr_of_mut!(byte).cast(), 1) } <= 0 {
            break;
        }
    }
}

/// Whether a keeper keeps `fd` open: the device descriptors and the handover it was given, nothing
/// else.
fn keeper_keeps(fd: RawFd, keep: &[RawFd]) -> bool {
    keep.contains(&fd)
}

/// Fork a process that holds `keep`'s descriptors until the desktop that follows writes its
/// handover byte, or for at most [`KEEPER_WAIT_MS`]. The parent exits as it normally would, and the
/// keeper is then the last holder of the framebuffers the planes scan out, so the picture stays
/// until the new desktop replaces it; when it goes, the buffers are freed with nothing on a plane.
///
/// The child makes only calls that are safe after a fork in a threaded process: `close`, `poll`,
/// `read` and `_exit`.
fn fork_keeper(keep: &[RawFd]) -> Option<libc::pid_t> {
    // SAFETY: see above; the child neither allocates nor takes a lock.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return None;
    }
    if pid > 0 {
        return Some(pid);
    }
    // SAFETY: this is the child, and every call below is one of the four named above.
    unsafe {
        // The display socket, the buses and the flight recorder's pipe belong to the run that is
        // ending. Closed first, so that the recorder sees it end.
        for fd in 0..3 {
            libc::close(fd);
        }
        let open_max = libc::sysconf(libc::_SC_OPEN_MAX);
        let open_max = if open_max > 0 { open_max } else { 1024 };
        for fd in 3..(open_max.min(65_536) as RawFd) {
            if !keeper_keeps(fd, keep) {
                libc::close(fd);
            }
        }
        let handover = match keep.last() {
            Some(fd) => *fd,
            None => libc::_exit(0),
        };
        let mut byte = 0u8;
        let mut poll = libc::pollfd {
            fd: handover,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let ready = libc::poll(&raw mut poll, 1, KEEPER_WAIT_MS);
            if ready <= 0 {
                break;
            }
            if libc::read(handover, std::ptr::addr_of_mut!(byte).cast(), 1) > 0 {
                break;
            }
        }
        libc::_exit(0);
    }
}

impl Inner {
    /// The GPU driving the output named `name` , and the output.
    fn lit_mut(&mut self, name: &str) -> Option<(&mut Gpu, crtc::Handle)> {
        self.gpus.values_mut().find_map(|gpu| {
            let crtc = gpu
                .outputs
                .iter()
                .find(|(_, lit)| lit.output.name() == name)
                .map(|(crtc, _)| *crtc)?;
            Some((gpu, crtc))
        })
    }
}

/// The renderer that draws for `target`'s outputs: the primary GPU's,
/// copying the frame over when `target` is another GPU.
fn renderer_for(
    renderers: &mut Renderers,
    primary: DrmNode,
    target: DrmNode,
    format: Fourcc,
) -> Result<Renderer<'_>, BackendError> {
    if target == primary {
        renderers.single_renderer(&primary)
    } else {
        renderers.renderer(&primary, &target, format)
    }
    .map_err(|error| failed("renderer", error))
}

/// The seat a login was handed, taken: its session, and the GPU that drives its displays opened
/// through it, so this login's descriptor is the display's master. Taken before anything else in
/// the process opens a GPU: a driver that opens the display's node itself (Mesa's EGL on a GPU
/// with no render node, as QEMU's 2D virtio GPU is) becomes its master when nobody holds it, and
/// the seat could not make its own descriptor the master after that.
pub struct Seat {
    session: LibSeatSession,
    notifier: LibSeatSessionNotifier,
    udev: UdevBackend,
    /// The primary GPU's node and the descriptor the seat opened it with.
    primary: (PathBuf, OwnedFd),
}

impl Seat {
    /// Take the seat this login was handed, and open its primary GPU through it.
    ///
    /// # Errors
    /// The seat, its devices or its GPU could not be taken.
    pub fn take() -> Result<Self, BackendError> {
        let (mut session, notifier) = LibSeatSession::new().map_err(|error| {
            let failure = seat_diag::diagnose_live(format!("{error:?}"));
            BackendError(failure.to_string())
        })?;
        let udev = UdevBackend::new(session.seat()).map_err(|error| failed("udev", error))?;
        let path = primary_gpu(&session.seat(), &udev)?;
        let fd = session
            .open(&path, GPU_OPEN_FLAGS)
            .map_err(|error| failed(&format!("open {}", path.display()), error))?;
        Ok(Self {
            session,
            notifier,
            udev,
            primary: (path, fd),
        })
    }
}

/// How a GPU's node is opened through the seat.
const GPU_OPEN_FLAGS: OFlags = OFlags::RDWR
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOCTTY)
    .union(OFlags::NONBLOCK);

/// The TTY backend. Created by [`DrmBackend::start`], which registers the session, udev, libinput
/// and the GPU in the compositor's loop.
pub struct DrmBackend {
    inner: Rc<RefCell<Inner>>,
    input: Rc<RefCell<libinput::Input>>,
    /// The loop the assists' timer is armed on.
    handle: LoopHandle<'static, LoopData>,
}

impl DrmBackend {
    /// Light the primary GPU's connected outputs on the `taken` seat and read its input devices.
    pub fn start(
        handle: &LoopHandle<'static, LoopData>,
        state: &mut State,
        config: DisplayConfig,
        taken: Seat,
    ) -> Result<Self, Error> {
        let Seat {
            session,
            notifier,
            udev,
            primary: (gpu_path, primary_fd),
        } = taken;
        let seat = session.seat();
        let following_restart = config.following_restart;
        let restart_handover = config.restart_handover;

        let mut libinput =
            LibinputContext::new_with_udev(LibinputSessionInterface::from(session.clone()));
        libinput
            .udev_assign_seat(&seat)
            .map_err(|()| BackendError(format!("libinput: seat {seat} not assigned")))?;

        let renderers = Renderers::new(GbmGlesBackend::with_factory(gles_renderer))
            .map_err(|error| failed("renderers", error))?;
        let inner = Rc::new(RefCell::new(Inner {
            session,
            libinput: libinput.clone(),
            gpus: HashMap::new(),
            renderers,
            primary: None,
            config,
            active: true,
            following_restart,
            restart_handover,
            handover: None,
            topology: String::new(),
            phase: PhaseWindow::default(),
        }));

        drive_primary(handle, &inner, state, &gpu_path, primary_fd)?;
        // The other GPUs drive their displays; one that cannot be opened leaves the rest working.
        let others =
            devices::filter_kms_nodes(udev.device_list().map(|(_, path)| path.to_path_buf()));
        for path in others.into_iter().filter(|path| *path != gpu_path) {
            add_gpu(handle, &inner, &path);
        }
        scan_connectors(&inner, state);
        arm_handover(&inner);

        let input = Rc::new(RefCell::new(libinput::Input::new(
            input_config::InputConfig::default(),
        )));
        let devices = Rc::clone(&input);
        let input_handle = handle.clone();
        handle
            .insert_source(
                input_source::Source::new(libinput),
                move |delivered, (), data| match delivered {
                    input_source::Delivered::Device(event) => {
                        let extent = pointer_extent(&data.state);
                        libinput::dispatch(&devices, &input_handle, event, &mut data.state, extent);
                    }
                    input_source::Delivered::Pad {
                        device,
                        action,
                        mode,
                    } => {
                        libinput::dispatch_pad(&devices, &device, action, mode, &mut data.state);
                    }
                },
            )
            .map_err(|error| failed("libinput source", error.error))?;

        let session_inner = Rc::clone(&inner);
        handle
            .insert_source(notifier, move |event, (), data| match event {
                SessionEvent::PauseSession => pause(&session_inner),
                SessionEvent::ActivateSession => {
                    resume(&session_inner);
                    // Another session may have left its own ramps.
                    data.state.gamma.forget_applied();
                    scan_connectors(&session_inner, &mut data.state);
                }
            })
            .map_err(|error| failed("session source", error.error))?;

        let udev_inner = Rc::clone(&inner);
        let udev_handle = handle.clone();
        handle
            .insert_source(udev, move |event, (), data| match event {
                UdevEvent::Changed { device_id } => {
                    if udev_inner.borrow().gpus.contains_key(&device_id) {
                        scan_connectors(&udev_inner, &mut data.state);
                    }
                }
                UdevEvent::Added { device_id, path } => {
                    if !udev_inner.borrow().gpus.contains_key(&device_id)
                        && !devices::filter_kms_nodes([path.clone()]).is_empty()
                    {
                        add_gpu(&udev_handle, &udev_inner, &path);
                        scan_connectors(&udev_inner, &mut data.state);
                    }
                }
                UdevEvent::Removed { device_id } => {
                    remove_gpu(&udev_inner, &udev_handle, &mut data.state, device_id);
                }
            })
            .map_err(|error| failed("udev source", error.error))?;

        Ok(Self {
            inner,
            input,
            handle: handle.clone(),
        })
    }
}

impl Backend for DrmBackend {
    fn render(&mut self, state: &mut State) -> Result<(), BackendError> {
        render_ready(&self.inner, state);
        Ok(())
    }

    fn describe(&self) -> &'static str {
        "drm-kms"
    }

    fn presents_async(&self) -> bool {
        // A frame is on the panel when its page flip retires, which the vertical blank reports.
        true
    }

    fn switch_vt(&mut self, vt: i32) -> Result<(), BackendError> {
        let mut inner = self.inner.borrow_mut();
        inner
            .session
            .change_vt(vt)
            .map_err(|error| BackendError(format!("switching to virtual terminal {vt}: {error:?}")))
    }

    fn keep_picture(&mut self, restarting: bool) {
        let mut inner = self.inner.borrow_mut();
        let handover = inner.restart_handover;
        if !keeps_picture(restarting, handover) {
            return;
        }
        let Some(handover) = handover else {
            return;
        };
        // A framebuffer is freed with the last descriptor of the open file it was made on, and
        // freeing one that a plane still scans out switches that plane off. The descriptors are
        // what the keeper holds, so the picture on every display survives this process.
        let mut keep: Vec<RawFd> = inner
            .gpus
            .values()
            .map(|gpu| gpu.manager.device().device_fd().as_raw_fd())
            .collect();
        keep.push(handover);
        // Pausing leaves every connector, plane and mode as it is, gives up master for the run that
        // follows and keeps the surfaces from clearing the hardware as they are dropped.
        for gpu in inner.gpus.values_mut() {
            gpu.manager.pause();
        }
        drop(inner);
        drain_handover(handover);
        if let Some(pid) = fork_keeper(&keep) {
            tracing::info!(pid, "the displays keep their picture for the restart");
        } else {
            tracing::warn!("the displays cannot keep their picture for the restart");
        }
    }
    fn output_capabilities(&self) -> Vec<crate::settings_bridge::Capability> {
        let inner = self.inner.borrow();
        let profiles = color::color_profiles();
        inner
            .gpus
            .values()
            .flat_map(|gpu| gpu.outputs.values())
            .filter(|lit| !lit.dark)
            .map(|lit| crate::settings_bridge::Capability {
                connector: lit.output.name(),
                builtin: lit.builtin,
                sink_hdr: lit.sink_hdr,
                hdr_unavailable: lit.hdr_unavailable,
                sink_vrr: lit.vrr_unavailable.is_none(),
                vrr_unavailable: lit.vrr_unavailable,
                unavailable_reason: None,
                color_profiles: profiles.clone(),
            })
            .collect()
    }

    fn output_colour(
        &self,
        output: &smithay::output::Output,
    ) -> tilo_color_pipeline::hdr_display::DisplayCapabilities {
        let inner = self.inner.borrow();
        inner
            .gpus
            .values()
            .flat_map(|gpu| gpu.outputs.values())
            .find(|lit| lit.output == *output)
            .map_or_else(
                tilo_color_pipeline::hdr_display::DisplayCapabilities::sdr_default,
                |lit| match &lit.hdr_display {
                    // What the sink takes, and only while the connector is actually being sent HDR.
                    Some(info) => tilo_color_pipeline::hdr_display::DisplayCapabilities::from_edid(
                        info,
                        lit.color.hdr_on,
                    ),
                    None => tilo_color_pipeline::hdr_display::DisplayCapabilities::sdr_default(),
                },
            )
    }

    fn output_hdr(&self, output: &smithay::output::Output) -> Option<crate::config::Hdr> {
        let inner = self.inner.borrow();
        inner
            .gpus
            .values()
            .flat_map(|gpu| gpu.outputs.values())
            .find(|lit| lit.output == *output && lit.color.hdr_on)
            .and_then(|lit| lit.color.pass.as_ref())
            .and_then(|pass| pass.wanted().hdr.clone())
    }

    fn backdrop(
        &mut self,
        state: &mut State,
        region: (usize, usize),
        request: &BackdropRequest,
    ) -> Result<Option<BackdropImage>, BackendError> {
        let mut inner = self.inner.borrow_mut();
        if !inner.active {
            return Ok(None);
        }
        let primary = inner.primary.ok_or_else(|| BackendError("no GPU".into()))?;
        let mut renderer = inner
            .renderers
            .single_renderer(&primary)
            .map_err(|error| failed("renderer", error))?;
        crate::backdrop::draw(renderer.as_mut(), state, region, request)
    }

    fn capture(
        &mut self,
        state: &mut State,
        frame: &crate::capture::Frame,
    ) -> Result<crate::capture::Copied, crate::capture::CaptureError> {
        let mut inner = self.inner.borrow_mut();
        if !inner.active {
            // Another session has the GPU.
            return Err(BackendError("the session is not active".into()).into());
        }
        let primary = inner.primary.ok_or_else(|| BackendError("no GPU".into()))?;
        let mut renderer = inner
            .renderers
            .single_renderer(&primary)
            .map_err(|error| failed("renderer", error))?;
        crate::capture::copy::<_, smithay::backend::renderer::gles::GlesTexture>(
            &mut renderer,
            state,
            frame,
        )
    }

    fn read_back(
        &mut self,
        state: &mut State,
        target: &crate::capture::Target,
        held: crate::capture::Held,
    ) -> Result<crate::backend::Screenshot, crate::capture::CaptureError> {
        let mut inner = self.inner.borrow_mut();
        if !inner.active {
            // Another session has the GPU.
            return Err(BackendError("the session is not active".into()).into());
        }
        let primary = inner.primary.ok_or_else(|| BackendError("no GPU".into()))?;
        let mut renderer = inner
            .renderers
            .single_renderer(&primary)
            .map_err(|error| failed("renderer", error))?;
        crate::capture::read_back::<_, smithay::backend::renderer::gles::GlesTexture>(
            &mut renderer,
            state,
            target,
            held,
        )
    }

    fn read_back_scaled(
        &mut self,
        state: &mut State,
        target: &crate::capture::Target,
        max: (u32, u32),
    ) -> Result<crate::backend::Screenshot, crate::capture::CaptureError> {
        let mut inner = self.inner.borrow_mut();
        if !inner.active {
            // Another session has the GPU.
            return Err(BackendError("the session is not active".into()).into());
        }
        let primary = inner.primary.ok_or_else(|| BackendError("no GPU".into()))?;
        let mut renderer = inner
            .renderers
            .single_renderer(&primary)
            .map_err(|error| failed("renderer", error))?;
        crate::capture::read_back_scaled::<_, smithay::backend::renderer::gles::GlesTexture>(
            &mut renderer,
            state,
            target,
            max,
        )
    }

    fn configure(
        &mut self,
        state: &mut State,
        changes: &[OutputChange],
        test: bool,
    ) -> Result<(), BackendError> {
        let mut inner = self.inner.borrow_mut();
        // Every mode is resolved before anything changes: all or nothing.
        let mut plan = Vec::with_capacity(changes.len());
        for change in changes {
            let (gpu, crtc) = inner
                .lit_mut(&change.name)
                .ok_or_else(|| BackendError(format!("{}: not lit", change.name)))?;
            let Some(lit) = gpu.outputs.get(&crtc) else {
                continue;
            };
            let mode = match change.mode {
                Some(request) => Some(drm_mode(&lit.modes, request).ok_or_else(|| {
                    BackendError(format!("{}: the display has no such mode", change.name))
                })?),
                None => None,
            };
            plan.push((gpu.node.dev_id(), crtc, mode, change));
        }
        if test {
            return Ok(());
        }
        let Inner {
            gpus, renderers, ..
        } = &mut *inner;
        for (device, crtc, mode, change) in plan {
            let Some(gpu) = gpus.get_mut(&device) else {
                continue;
            };
            let Some(lit) = gpu.outputs.get_mut(&crtc) else {
                continue;
            };
            if let Some(mode) = mode {
                let mut renderer = renderers
                    .single_renderer(&gpu.render)
                    .map_err(|error| failed("renderer", error))?;
                lit.surface
                    .use_mode::<_, OutputRenderElement<Renderer<'_>>>(
                        mode,
                        &mut renderer,
                        &DrmOutputRenderElements::default(),
                    )
                    .map_err(|error| failed(&format!("{}: mode", change.name), error))?;
                // The new mode reaches the screen with this output's next commit, which trains the
                // link when the mode needs it: the wake is judged once a frame follows that commit.
                if change.enabled {
                    lit.begin_wake("mode");
                }
                let output_mode = OutputMode::from(mode);
                lit.output
                    .change_current_state(Some(output_mode), None, None, None);
                lit.interval = refresh_interval(output_mode.refresh);
            }
            apply_placement(state, &lit.output, change);
            // The colour pass is sized for the old mode, scale and rotation.
            lit.color.pass = None;
            lit.color.refused = None;
            lit.next_frame = Instant::now();
            if !change.enabled
                && let Some(mode) = lit.output.current_mode()
            {
                let size = (
                    u16::try_from(mode.size.w).unwrap_or(0),
                    u16::try_from(mode.size.h).unwrap_or(0),
                );
                tracing::info!(
                    "{}",
                    topology::connector_attempt_line(
                        &gpu.path,
                        &change.name,
                        size,
                        topology::ConnectorAttempt::Disabled
                    )
                );
            }
        }
        log_topology(&mut inner, state);
        Ok(())
    }

    fn set_power(&mut self, state: &mut State, name: &str, on: bool) -> Result<(), BackendError> {
        let mut inner = self.inner.borrow_mut();
        // A configuration that turned an output off or on changes what is driven.
        log_topology(&mut inner, state);
        let (gpu, crtc) = inner
            .lit_mut(name)
            .ok_or_else(|| BackendError(format!("{name}: not lit")))?;
        let Some(lit) = gpu.outputs.get_mut(&crtc) else {
            return Ok(());
        };
        if on != lit.dark {
            return Ok(());
        }
        if on {
            // The next queued frame commits the CRTC active again; it has to be a whole frame, the
            // old buffers are gone.
            lit.surface.reset_buffers();
            lit.next_frame = Instant::now();
            lit.off_owed = false;
            lit.begin_wake("dpms");
        } else {
            match lit
                .surface
                .with_compositor(smithay::backend::drm::compositor::DrmCompositor::clear)
            {
                Ok(()) => {}
                // The frame before is still in flight: the crtc is switched off on a later pass.
                Err(DrmError::Access(access)) if retry_later(&access.source) => {
                    lit.off_owed = true;
                }
                Err(error) => return Err(failed(&format!("{name}: switch off"), error)),
            }
            lit.queued = false;
        }
        lit.dark = !on;
        tracing::info!(output = name, on, "panel power");
        drop(inner);
        if on {
            // A wake is the person asking for the displays: a connected one that could not be lit
            // before gets another attempt.
            scan_connectors(&self.inner, state);
        }
        Ok(())
    }

    /// Through the CRTC's legacy gamma ioctl, which atomic drivers turn into their `GAMMA_LUT` :
    /// the display engine applies it after the planes are blended, so it holds for directly
    /// scanned-out buffers too.
    fn set_gamma(
        &mut self,
        _state: &mut State,
        name: &str,
        ramp: Option<&crate::gamma::Ramp>,
    ) -> Result<(), BackendError> {
        let mut inner = self.inner.borrow_mut();
        let (gpu, crtc) = inner
            .lit_mut(name)
            .ok_or_else(|| BackendError(format!("{name}: not lit")))?;
        let device = gpu.manager.device();
        let identity;
        let ramp = if let Some(ramp) = ramp {
            ramp
        } else {
            identity = crate::gamma::Ramp::identity(gamma_size(device, crtc).unwrap_or(0));
            &identity
        };
        device
            .set_gamma(crtc, &ramp.red, &ramp.green, &ramp.blue)
            .map_err(|error| failed(&format!("{name}: gamma ramp"), error))
    }

    fn set_display_config(&mut self, config: &DisplayConfig) {
        self.inner.borrow_mut().config = config.clone();
    }

    fn set_input_config(&mut self, _state: &mut State, config: input_config::InputConfig) {
        self.input.borrow_mut().set_config(config);
        libinput::arm_ticker(&self.input, &self.handle);
    }

    fn set_assists(&mut self, state: &mut State, assists: &crate::Assists) {
        let released = self
            .input
            .borrow_mut()
            .set_assists(assists, std::time::Instant::now());
        for event in released {
            state.handle_input(event);
        }
        libinput::arm_ticker(&self.input, &self.handle);
    }

    fn next_deadline(&self, state: &State) -> Option<Instant> {
        let inner = self.inner.borrow();
        inner
            .gpus
            .values()
            .flat_map(|gpu| gpu.outputs.values())
            .filter(|lit| !lit.dark && state.redraw_owed(&lit.output))
            // A frame already queued is shown at the blank it was built for: what changed since is
            // drawn in the frame built after it.
            .filter_map(|lit| {
                if lit.queued {
                    lit.pacing
                        .queued_next_frame(lit.interval, lit.vrr == Vrr::On)
                } else {
                    Some(lit.next_frame)
                }
            })
            .min()
    }
}

/// Draw every output that is not waiting for a vertical blank and whose next frame is due.
fn render_ready(inner: &Rc<RefCell<Inner>>, state: &mut State) {
    let mut inner = inner.borrow_mut();
    if !inner.active {
        return;
    }
    let Inner {
        gpus,
        renderers,
        primary,
        config,
        phase,
        ..
    } = &mut *inner;
    let Some(primary) = *primary else {
        return;
    };
    let now = Instant::now();
    for gpu in gpus.values_mut() {
        render_gpu(gpu, renderers, primary, config, state, now, phase);
    }
    if let Some(line) = phase.take(Instant::now()) {
        eprintln!("{line}");
    }
}

/// Draw `gpu` 's outputs that are due.
fn render_gpu(
    gpu: &mut Gpu,
    renderers: &mut Renderers,
    primary: DrmNode,
    config: &DisplayConfig,
    state: &mut State,
    now: Instant,
    phase: &mut PhaseWindow,
) {
    let Gpu {
        manager,
        outputs,
        render,
        ..
    } = gpu;
    let device = manager.device();
    for lit in outputs.values_mut() {
        if lit.off_owed {
            match lit
                .surface
                .with_compositor(smithay::backend::drm::compositor::DrmCompositor::clear)
            {
                Ok(()) => lit.off_owed = false,
                Err(DrmError::Access(access)) if retry_later(&access.source) => {}
                Err(error) => {
                    tracing::warn!(?error, output = lit.output.name(), "CRTC not switched off");
                    lit.off_owed = false;
                }
            }
        }
        if lit.queued
            && lit.wake.as_ref().is_some_and(|wake| !wake.judged)
            && now.saturating_duration_since(lit.queued_at) > LINK_WAIT
        {
            // No vertical blank after the modeset: the link did not come up.
            judge_wake(
                lit,
                device,
                &**state.idle.dimmer.backlight(),
                Some(WakeStage::Link),
            );
        }
        if lit.queued || lit.dark || now < lit.next_frame {
            continue;
        }
        // Nothing new to show: an idle output draws nothing.
        if !state.take_redraw(&lit.output) {
            continue;
        }
        // The build starts at its deadline; a wakeup a refresh or more past it is off the grid, and
        // starts it.
        let start = if now.saturating_duration_since(lit.next_frame) < lit.interval {
            lit.next_frame
        } else {
            now
        };
        let name = lit.output.name();
        lit.follow_vrr(vrr_wanted(
            lit.vrr != Vrr::Unable,
            config.variable_refresh.contains(&name),
            state.fullscreen_on(&lit.output),
        ));
        let mut renderer = match renderer_for(renderers, primary, *render, lit.surface.format()) {
            Ok(renderer) => renderer,
            Err(error) => {
                tracing::warn!(%error, output = name, "no renderer");
                continue;
            }
        };
        let wanted = color::Wanted {
            profile: config.color_profiles.get(&name).cloned(),
            hdr: config.hdr.get(&name).cloned(),
            filter: crate::a11y::visual(&lit.output).color_filter,
        };
        // An output another GPU shows gets a copy in its swapchain's format; only one the primary
        // draws directly changes depth.
        let depth = (*render == primary).then(|| manager.allocator());
        lit.follow_color(wanted, &mut renderer, device, depth);
        // What the scene draws while the HDR layers in it are recorded.
        let hdr = lit
            .color
            .pass
            .as_ref()
            .is_some_and(|pass| pass.wanted().hdr.is_some());
        let frame = frame_scene(&mut renderer, state, &lit.output, hdr);
        draw_output(lit, &mut renderer, &frame, state, device, now, phase);
        if lit.queued {
            lit.pacing.queued(start, Instant::now(), lit.interval);
        } else {
            lit.next_frame = lit.pacing.idle(now, lit.interval, lit.vrr == Vrr::On);
        }
    }
}

/// Draw `frame` for `lit` and queue it: through a colour pass when one is due, else the scene
/// as built.
fn draw_output<'r>(
    lit: &mut Lit,
    renderer: &mut Renderer<'r>,
    frame: &Frame<'r>,
    state: &mut State,
    device: &DrmDevice,
    now: Instant,
    phase: &mut PhaseWindow,
) {
    match lit.color.pass.take() {
        Some(mut pass) => {
            match pass.render(renderer, frame.scene(), &frame.weights, &frame.layers) {
                Ok(states) => {
                    submit(
                        lit,
                        renderer,
                        &[&pass],
                        Some(&states),
                        state,
                        device,
                        now,
                        phase,
                    );
                }
                Err(error) => {
                    tracing::warn!(%error, output = lit.output.name(), "colour pass skipped");
                    submit(lit, renderer, &frame.plain, None, state, device, now, phase);
                }
            }
            lit.color.pass = Some(pass);
        }
        None => submit(lit, renderer, &frame.plain, None, state, device, now, phase),
    }
}

/// Everything `output` shows: the pointer in front, and the desktop.
fn scene_elements<'r>(
    renderer: &mut Renderer<'r>,
    state: &State,
    output: &Output,
) -> Vec<OutputRenderElement<Renderer<'r>>> {
    let mut elements = state.cursor_elements(renderer, output);
    elements.extend(output_elements(renderer, state, output));
    elements
}

/// What an output shows this frame.
struct Frame<'r> {
    /// The scene with the layers' renditions in place, as an SDR output draws it.
    plain: Vec<OutputRenderElement<Renderer<'r>>>,
    /// The same scene with the renditions replaced by black, so the layers' own light can be added
    /// to what they leave; empty when the layers are not composited.
    black: Vec<OutputRenderElement<Renderer<'r>>>,
    /// The same scene with each layer in its weight channel colour, which says how much of it shows
    /// through every pixel; likewise empty.
    weights: Vec<OutputRenderElement<Renderer<'r>>>,
    /// The HDR layers the scene drew, bottom to top.
    layers: Vec<HdrLayer>,
}

impl<'r> Frame<'r> {
    /// The scene to draw.
    fn scene(&self) -> &[OutputRenderElement<Renderer<'r>>] {
        if self.black.is_empty() {
            &self.plain
        } else {
            &self.black
        }
    }
}

/// The frame `output` draws, recording the HDR layers in it. An HDR output composites them at their
/// own precision: the scene is drawn once with their renditions out of it and once with each in its
/// weight channel colour, and what the shader reads both for.
fn frame_scene<'r>(
    renderer: &mut Renderer<'r>,
    state: &State,
    output: &Output,
    hdr: bool,
) -> Frame<'r> {
    let recording = HdrLayerRecording::begin();
    let plain = scene_elements(renderer, state, output);
    let layers = recording.finish();
    let mut frame = Frame {
        plain,
        black: Vec::new(),
        weights: Vec::new(),
        layers,
    };
    if !hdr || frame.layers.is_empty() {
        return frame;
    }
    let channels: Vec<(u64, u8)> = frame
        .layers
        .iter()
        .map(|layer| (layer.plane.id(), layer.channel))
        .collect();
    frame.black = {
        let _black = crate::hdr::black();
        scene_elements(renderer, state, output)
    };
    {
        let _lit = crate::hdr::lit(&channels);
        frame.weights = scene_elements(renderer, state, output);
    }
    frame
}

/// Compose `elements` onto `lit` and queue the frame. `states` : where the clients' surfaces were
/// drawn, when that was an offscreen pass rather than this composition.
fn submit<'r, E: RenderElement<Renderer<'r>>>(
    lit: &mut Lit,
    renderer: &mut Renderer<'r>,
    elements: &[E],
    states: Option<&RenderElementStates>,
    state: &mut State,
    device: &DrmDevice,
    now: Instant,
    phase: &mut PhaseWindow,
) {
    let started = Instant::now();
    match lit
        .surface
        .render_frame(renderer, elements, BACKGROUND, FrameFlags::DEFAULT)
    {
        Ok(frame) => {
            // Clients draw their next frame now; an output with nothing new is asked again one
            // refresh later.
            //
            // A colour pass drew the frame itself, so nothing in it was scanned out alone.
            let scanned_alone = states.is_none();
            let states = states.unwrap_or(&frame.states);
            let bytes = lit.output.current_mode().map_or(0, |mode| {
                phase::output_bytes(
                    (
                        u32::try_from(mode.size.w).unwrap_or(0),
                        u32::try_from(mode.size.h).unwrap_or(0),
                    ),
                    lit.surface.format(),
                )
            });
            phase.record(
                Instant::now(),
                FrameCost {
                    direct: scanned_alone
                        && phase::all_scanned_out(
                            states.states.values().map(|shown| shown.presentation_state),
                        ),
                    submit_us: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
                    output_bytes: bytes,
                },
            );
            if let Some(feedback) = &lit.feedback {
                state.send_scanout_feedback(
                    &lit.output,
                    states,
                    &feedback.render,
                    &feedback.scanout,
                );
            }
            let presentation = state.frame_drawn(&lit.output, Some(states));
            if frame.is_empty {
                presentation.shown(state, Shown::Host);
            } else {
                match lit.surface.queue_frame(Some(presentation)) {
                    Ok(()) => {
                        lit.queued = true;
                        lit.queued_at = now;
                    }
                    // The crtc still has the commit before this frame in flight: this frame goes
                    // out on a later pass, and the output is drawn again for it.
                    Err(FrameError::DrmError(DrmError::Access(access)))
                        if retry_later(&access.source) =>
                    {
                        lit.queued = false;
                        state.mark_redraw(
                            &lit.output,
                            tilo_frame_metrics::paint_reason::PRESENTATION,
                        );
                    }
                    Err(error) => {
                        tracing::warn!(?error, output = lit.output.name(), "frame not queued");
                        if lit.wake.is_some() {
                            judge_wake(
                                lit,
                                device,
                                &**state.idle.dimmer.backlight(),
                                Some(WakeStage::Commit),
                            );
                        }
                    }
                }
            }
        }
        Err(error) => {
            tracing::warn!(?error, output = lit.output.name(), "frame not rendered");
            state
                .frame_drawn(&lit.output, None)
                .shown(state, Shown::Host);
        }
    }
}

fn vblank(
    inner: &Rc<RefCell<Inner>>,
    state: &State,
    device: u64,
    crtc: crtc::Handle,
    metadata: Option<&DrmEventMetadata>,
) {
    let mut inner = inner.borrow_mut();
    let Inner {
        gpus,
        phase: window,
        ..
    } = &mut *inner;
    let Some(gpu) = gpus.get_mut(&device) else {
        return;
    };
    let device = gpu.manager.device();
    let Some(lit) = gpu.outputs.get_mut(&crtc) else {
        return;
    };
    let mut retired = false;
    match lit.surface.frame_submitted() {
        Ok(Some(Some(presentation))) => {
            presentation.shown(state, vblank_shown(metadata));
            retired = true;
        }
        Ok(Some(None)) => retired = true,
        Ok(None) => {}
        Err(error) => tracing::warn!(?error, output = lit.output.name(), "page flip not retired"),
    }
    lit.queued = false;
    if retired {
        window.flip();
    }
    let shown = vblank_instant(metadata);
    lit.next_frame = lit.pacing.shown(shown, lit.interval, lit.vrr == Vrr::On);
    lit.pacing.log(&lit.output.name(), shown, lit.interval);
    match lit.wake.as_mut() {
        // The link is up; what the kernel holds says the rest.
        Some(wake) if !wake.judged => {
            judge_wake(lit, device, &**state.idle.dimmer.backlight(), None);
        }
        Some(wake) => {
            if let Some(line) = wake
                .check
                .first_flip(u32::from(lit.connector), Instant::now())
            {
                tracing::info!("{line}");
            }
            if wake.check.settled() {
                lit.wake = None;
            }
        }
        None => {}
    }
    if retired {
        let done = inner.handover.as_mut().is_some_and(|handover| {
            handover.awaiting.is_empty() || {
                handover.presented(crtc);
                handover.awaiting.is_empty()
            }
        });
        if done {
            inner.handover = None;
        }
    }
}

/// Variable refresh engages only for a fullscreen window on an output that allows and supports it.
/// The desktop stays at the fixed rate: uneven UI frame times make many panels flicker in
/// brightness when the refresh rate follows them.
fn vrr_wanted(capable: bool, allowed: bool, fullscreen_here: bool) -> bool {
    capable && allowed && fullscreen_here
}

impl Lit {
    /// Bring the output's colour pass, HDR signal and swapchain depth to
    /// `wanted`; `depth` is the allocator for a swapchain of another depth,
    /// `None` keeps the depth.
    fn follow_color(
        &mut self,
        mut wanted: color::Wanted,
        renderer: &mut Renderer<'_>,
        device: &DrmDevice,
        depth: Option<&Allocator>,
    ) {
        let current = self.color.pass.as_ref().map(color::ColorPass::wanted);
        if current.map_or_else(|| wanted.plain(), |current| *current == wanted) {
            return;
        }
        if self.color.refused.as_ref() == Some(&wanted) {
            return;
        }
        let name = self.output.name();
        if wanted.hdr.is_some() || self.color.hdr_on {
            match color::signal_hdr(device, self.connector, wanted.hdr.as_ref()) {
                Ok(()) => self.color.hdr_on = wanted.hdr.is_some(),
                Err(error) => {
                    tracing::warn!(%error, output = name, "HDR signal not switched");
                    self.color.refused = Some(wanted.clone());
                    wanted.hdr = None;
                }
            }
        }
        self.color.pass = if wanted.plain() {
            None
        } else {
            match color::ColorPass::new(renderer, &self.output, wanted.clone()) {
                Ok(pass) => Some(pass),
                Err(error) => {
                    tracing::warn!(%error, output = name, "colour pass not set up");
                    self.color.refused = Some(wanted);
                    None
                }
            }
        };
        if let Some(allocator) = depth {
            self.follow_depth(renderer, allocator);
        }
        // A whole frame, through the new pass.
        self.surface.reset_buffers();
    }

    /// Ten bits a channel while the output signals HDR, eight otherwise: the first format of
    /// [`color::depth_formats`] the primary plane takes.
    fn follow_depth(&self, renderer: &mut Renderer<'_>, allocator: &Allocator) {
        let gles: &mut GlesRenderer = renderer.as_mut();
        let renderable: Vec<DrmFormat> = gles
            .egl_context()
            .dmabuf_render_formats()
            .iter()
            .copied()
            .collect();
        let current = self.surface.format();
        let candidates = color::depth_formats(self.color.hdr_on, current, |code| {
            renderable.iter().any(|format| format.code == code)
        });
        let name = self.output.name();
        for code in candidates {
            let modifiers = renderable
                .iter()
                .filter(|format| format.code == code)
                .map(|format| format.modifier);
            match self.surface.with_compositor(|compositor| {
                compositor.set_format(allocator.clone(), code, modifiers)
            }) {
                Ok(()) => {
                    tracing::info!(output = name, ?code, "swapchain format");
                    return;
                }
                Err(error) => {
                    tracing::debug!(?error, output = name, ?code, "swapchain format refused");
                }
            }
        }
        if self.color.hdr_on && !color::HDR_FORMATS.contains(&current) {
            tracing::warn!(output = name, ?current, "HDR without a 10-bit swapchain");
        }
    }

    /// Engage or release variable refresh for the next frame. A driver that refuses it is not asked
    /// again for this output.
    fn follow_vrr(&mut self, wanted: bool) {
        if self.vrr == Vrr::Unable || wanted == (self.vrr == Vrr::On) {
            return;
        }
        match self
            .surface
            .with_compositor(|compositor| compositor.use_vrr(wanted))
        {
            Ok(()) => {
                self.vrr = if wanted { Vrr::On } else { Vrr::Off };
                tracing::info!(output = self.output.name(), on = wanted, "variable refresh");
            }
            Err(error) => {
                tracing::warn!(
                    ?error,
                    output = self.output.name(),
                    "variable refresh refused"
                );
                self.vrr = Vrr::Unable;
                self.vrr_unavailable = Some(AdaptiveSyncUnavailable::DriverRejected);
            }
        }
    }

    /// The output is asked to light after being dark (`reason`: `dpms`,
    /// `resume`), to come up for the first time (`hotplug`) or to show
    /// another mode (`mode`): its wake is judged once the light-up is
    /// known.
    fn begin_wake(&mut self, reason: &'static str) {
        if self.wake.is_none() {
            self.wake = Some(Wake {
                check: WakeCheck::new(Instant::now(), reason, None),
                judged: false,
            });
        }
    }
}

/// Judge `lit` 's wake, `observed` the stage seen not to happen (else read back from the kernel),
/// and write its record. A first failure redoes the modeset from the CRTC switched off, which
/// retrains the link and re-enables the panel; a second is final for this wake.
fn judge_wake(
    lit: &mut Lit,
    device: &DrmDevice,
    backlight: &dyn crate::dim::Backlight,
    observed: Option<WakeStage>,
) {
    let Some(wake) = lit.wake.as_mut() else {
        return;
    };
    let read = LitState {
        crtc_active: crtc_active(device, lit.surface.crtc()),
        connector: match device
            .get_connector(lit.connector, false)
            .map(|info| info.state())
        {
            Ok(connector::State::Connected) => "connected",
            Ok(connector::State::Disconnected) => "disconnected",
            _ => "unknown",
        },
        backlight_powered: lit.builtin.then(|| backlight.powered()).flatten(),
        backlight: lit.builtin.then(|| backlight.describe()).flatten(),
    };
    let verdict = wake.check.judge(observed.or_else(|| read.failed_stage()));
    let line = wake
        .check
        .record(u32::from(lit.connector), verdict, &read, Instant::now());
    match verdict {
        WakeVerdict::Lit => {
            tracing::info!("{line}");
            wake.judged = true;
        }
        WakeVerdict::Redo(_) => {
            tracing::warn!("{line}");
            if let Err(error) = lit
                .surface
                .with_compositor(smithay::backend::drm::compositor::DrmCompositor::clear)
            {
                tracing::warn!(
                    ?error,
                    output = lit.output.name(),
                    "CRTC not switched off for the redo"
                );
            }
            lit.surface.reset_buffers();
            lit.queued = false;
            lit.next_frame = Instant::now();
        }
        WakeVerdict::Failed(_) => {
            tracing::warn!("{line}");
            lit.wake = None;
        }
    }
}

/// The entries of `crtc` 's gamma ramp; `None` when it has none.
fn gamma_size(device: &DrmDevice, crtc: crtc::Handle) -> Option<usize> {
    let info = device.get_crtc(crtc).ok()?;
    usize::try_from(info.gamma_length())
        .ok()
        .filter(|size| *size >= 2)
}

/// Whether `crtc` reads back active (its atomic `ACTIVE` , else a bound mode); `None` when it
/// cannot be read.
fn crtc_active(device: &DrmDevice, crtc: crtc::Handle) -> Option<bool> {
    let active = device.get_properties(crtc).ok().and_then(|properties| {
        properties.iter().find_map(|(handle, value)| {
            let info = device.get_property(*handle).ok()?;
            (info.name().to_bytes() == b"ACTIVE").then_some(*value != 0)
        })
    });
    active.or_else(|| device.get_crtc(crtc).ok().map(|info| info.mode().is_some()))
}

/// How a vertical blank reports its frame: the kernel's monotonic time and counter, or our clock
/// when it gave none (or a realtime stamp).
fn vblank_shown(metadata: Option<&DrmEventMetadata>) -> Shown {
    match metadata {
        Some(DrmEventMetadata {
            time: DrmEventTime::Monotonic(time),
            sequence,
        }) => Shown::Vblank {
            time: *time,
            sequence: *sequence,
        },
        _ => Shown::Host,
    }
}

/// When a vertical blank happened: the kernel's monotonic stamp, or now when it gave none.
fn vblank_instant(metadata: Option<&DrmEventMetadata>) -> Instant {
    let now = Instant::now();
    let Some(DrmEventMetadata {
        time: DrmEventTime::Monotonic(time),
        ..
    }) = metadata
    else {
        return now;
    };
    let clock = smithay::reexports::rustix::time::clock_gettime(
        smithay::reexports::rustix::time::ClockId::Monotonic,
    );
    let clock = Duration::new(
        u64::try_from(clock.tv_sec).unwrap_or(0),
        u32::try_from(clock.tv_nsec).unwrap_or(0),
    );
    now.checked_sub(clock.saturating_sub(*time)).unwrap_or(now)
}

fn pause(inner: &Rc<RefCell<Inner>>) {
    let mut inner = inner.borrow_mut();
    inner.active = false;
    inner.libinput.suspend();
    for gpu in inner.gpus.values_mut() {
        gpu.manager.pause();
    }
}

fn resume(inner: &Rc<RefCell<Inner>>) {
    let mut inner = inner.borrow_mut();
    if inner.libinput.resume().is_err() {
        tracing::warn!("libinput did not resume");
    }
    for gpu in inner.gpus.values_mut() {
        if let Err(error) = gpu.manager.activate(false) {
            tracing::warn!(?error, path = %gpu.path.display(), "GPU did not reactivate");
        }
        for lit in gpu.outputs.values_mut() {
            // What was on screen before the switch is gone.
            lit.surface.reset_buffers();
            lit.queued = false;
            lit.next_frame = Instant::now();
            if !lit.dark {
                lit.begin_wake("resume");
            }
        }
    }
    inner.active = true;
}

/// Open the primary GPU, which renders every output, and offer its formats to clients.
fn drive_primary(
    handle: &LoopHandle<'static, LoopData>,
    inner: &Rc<RefCell<Inner>>,
    state: &mut State,
    path: &Path,
    opened: OwnedFd,
) -> Result<(), BackendError> {
    let primary = drive_gpu(handle, inner, path, opened)?;
    let mut inner = inner.borrow_mut();
    inner.primary = Some(primary.render);
    let formats = inner
        .renderers
        .single_renderer(&primary.render)
        .map_err(|error| failed("renderer", error))?
        .dmabuf_formats()
        .iter()
        .copied()
        .collect();
    state.enable_dmabuf(formats, Some(primary.alloc));
    // Shared memory is uploaded on the GPU that renders.
    let shm_formats: Vec<_> = inner
        .renderers
        .single_renderer(&primary.render)
        .map_err(|error| failed("renderer", error))?
        .shm_formats()
        .collect();
    state.offer_shm_formats(shm_formats);
    let capture_formats: Vec<_> = inner
        .renderers
        .single_renderer(&primary.render)
        .map_err(|error| failed("renderer", error))?
        .as_mut()
        .egl_context()
        .dmabuf_render_formats()
        .iter()
        .copied()
        .collect();
    state.enable_dmabuf_capture(primary.alloc.dev_id(), capture_formats);
    inner.gpus.insert(primary.node.dev_id(), primary);
    Ok(())
}

/// Open the GPU at `path` and drive its displays, rendered by the primary.
fn add_gpu(handle: &LoopHandle<'static, LoopData>, inner: &Rc<RefCell<Inner>>, path: &Path) {
    match open_gpu(handle, inner, path) {
        Ok(gpu) => {
            tracing::info!(path = %path.display(), "GPU added");
            inner.borrow_mut().gpus.insert(gpu.node.dev_id(), gpu);
        }
        Err(error) => tracing::warn!(%error, path = %path.display(), "GPU not driven"),
    }
}

fn remove_gpu(
    inner: &Rc<RefCell<Inner>>,
    handle: &LoopHandle<'static, LoopData>,
    state: &mut State,
    device: u64,
) {
    let mut inner = inner.borrow_mut();
    let Some(gpu) = inner.gpus.remove(&device) else {
        return;
    };
    tracing::warn!(path = %gpu.path.display(), "GPU removed");
    for lit in gpu.outputs.values() {
        state.remove_output(&lit.output);
    }
    handle.remove(gpu.token);
    inner.renderers.as_mut().remove_node(&gpu.render);
    if inner.primary == Some(gpu.render) {
        // Another GPU renders from now on.
        inner.primary = inner.gpus.values().next().map(|gpu| gpu.render);
    }
}

/// The GPU whose connectors to drive: udev's primary, else the one with the most connected
/// connectors.
/// udev's primary is followed unless its node provably cannot scan out: a board can hand out a
/// render-only `cardN` for its GPU (the Raspberry Pi's V3D, for one) while the display controller's
/// node beside it drives the outputs, and only the latter carries connectors.
fn primary_gpu(seat: &str, udev: &UdevBackend) -> Result<PathBuf, BackendError> {
    let sysfs = Path::new("/sys/class/drm");
    if let Ok(Some(path)) = udev::primary_gpu(seat)
        && devices::has_connectors(&path, sysfs) != Some(false)
    {
        return Ok(path);
    }
    let candidates =
        devices::filter_kms_nodes(udev.device_list().map(|(_, path)| path.to_path_buf()));
    devices::order_by_connected_connectors(candidates, sysfs)
        .into_iter()
        .next()
        .ok_or_else(|| BackendError(format!("no KMS device on seat {seat}")))
}

/// Open the GPU at `path` through the seat and drive its displays.
fn open_gpu(
    handle: &LoopHandle<'static, LoopData>,
    inner: &Rc<RefCell<Inner>>,
    path: &Path,
) -> Result<Gpu, BackendError> {
    let fd = inner
        .borrow_mut()
        .session
        .open(path, GPU_OPEN_FLAGS)
        .map_err(|error| failed(&format!("open {}", path.display()), error))?;
    drive_gpu(handle, inner, path, fd)
}

/// Drive the displays of the GPU at `path`, which the seat opened as `fd`.
fn drive_gpu(
    handle: &LoopHandle<'static, LoopData>,
    inner: &Rc<RefCell<Inner>>,
    path: &Path,
    fd: OwnedFd,
) -> Result<Gpu, BackendError> {
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let node = DrmNode::from_file(fd.clone()).map_err(|error| failed("DRM node", error))?;
    let render = node
        .node_with_type(NodeType::Render)
        .and_then(Result::ok)
        .unwrap_or(node);
    // Opening a device resets every connector and plane it finds, which is what a login wants and
    // the opposite of what a desktop restarting in place does: its displays already run the modes
    // it is about to ask for, and their planes hold the last picture.
    let following_restart = inner.borrow().following_restart;
    let (device, notifier) = DrmDevice::new(fd.clone(), !following_restart)
        .map_err(|error| failed("DRM device", error))?;
    let gbm = GbmDevice::new(fd).map_err(|error| failed("GBM device", error))?;
    let (renderer_formats, alloc) = {
        let mut inner = inner.borrow_mut();
        inner
            .renderers
            .as_mut()
            .add_node(render, gbm.clone())
            .map_err(|error| failed("EGL display", error))?;
        let mut renderer = inner
            .renderers
            .single_renderer(&render)
            .map_err(|error| failed("renderer", error))?;
        let alloc = if render == node {
            EGLDevice::device_for_display(renderer.as_mut().egl_context().display())
                .ok()
                .and_then(|device| device.try_get_render_node().ok().flatten())
                .unwrap_or(render)
        } else {
            render
        };
        let formats = renderer
            .dmabuf_formats()
            .iter()
            .copied()
            .collect::<Vec<_>>();
        (formats, alloc)
    };
    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(render));
    let mut manager = Manager::new(
        device,
        allocator,
        exporter,
        Some(gbm),
        color::SDR_FORMATS,
        renderer_formats,
    );
    // A desktop that restarts in place already has a picture on every plane: no warm-up frame of
    // its own, so that picture stays until its first real frame replaces it.
    manager.set_initial_frame(!following_restart);

    let vblank_inner = Rc::clone(inner);
    let dev_id = node.dev_id();
    let token = handle
        .insert_source(notifier, move |event, metadata, data| match event {
            DrmEvent::VBlank(crtc) => {
                vblank(&vblank_inner, &data.state, dev_id, crtc, metadata.as_ref());
                // A frame drawn when a display's vertical blank arrives starts and ends the visual
                // alert as the session's own frames do.
                crate::a11y::begin_frame(&mut data.state, Instant::now());
                render_ready(&vblank_inner, &mut data.state);
            }
            DrmEvent::Error(error) => tracing::warn!(?error, "DRM device error"),
        })
        .map_err(|error| failed("DRM source", error.error))?;
    Ok(Gpu {
        node,
        render,
        alloc,
        path: path.to_path_buf(),
        manager,
        outputs: HashMap::new(),
        token,
    })
}

/// A GPU's renderer. On panfrost (Mali) it runs without per-texture fences: such a fence makes the
/// driver submit every draw as its own batch, each reloading and writing back the whole
/// framebuffer; KMS waits for the frame through the scanout buffer's implicit fence instead.
fn gles_renderer(
    display: &EGLDisplay,
) -> Result<GlesRenderer, smithay::backend::renderer::multigpu::gbm::Error> {
    let panfrost = EGLDevice::device_for_display(display)
        .and_then(|device| device.drm_device_path())
        .ok()
        .and_then(|path| driver_of(&path))
        .is_some_and(|driver| driver == "panfrost");
    let context = EGLContext::new(display)?;
    // SAFETY: the context is current only on this thread, the loop's.
    let renderer = if panfrost {
        let capabilities = unsafe { GlesRenderer::supported_capabilities(&context) }?
            .into_iter()
            .filter(|capability| {
                !matches!(capability, Capability::Fencing | Capability::ExportFence)
            });
        unsafe { GlesRenderer::with_capabilities(context, capabilities) }
    } else {
        unsafe { GlesRenderer::new(context) }
    };
    Ok(renderer?)
}

/// The kernel driver behind a DRM device node (`/dev/dri/card0`).
fn driver_of(path: &Path) -> Option<String> {
    let name = path.file_name()?;
    let driver =
        std::fs::read_link(Path::new("/sys/class/drm").join(name).join("device/driver")).ok()?;
    Some(driver.file_name()?.to_string_lossy().into_owned())
}

/// Light connectors that became connected, drop those that went away, on every GPU.
fn scan_connectors(inner: &Rc<RefCell<Inner>>, state: &mut State) {
    let mut inner = inner.borrow_mut();
    let Inner {
        gpus,
        renderers,
        config,
        primary,
        ..
    } = &mut *inner;
    let Some(primary) = *primary else {
        return;
    };
    let devices: Vec<u64> = gpus.keys().copied().collect();
    for device in devices {
        // Names other GPUs' outputs already have: a connector of the same name here is told apart
        // by its card.
        let taken: HashSet<String> = gpus
            .iter()
            .filter(|(id, _)| **id != device)
            .flat_map(|(_, gpu)| gpu.outputs.values().map(|lit| lit.output.name()))
            .collect();
        if let Some(gpu) = gpus.get_mut(&device) {
            scan_gpu(gpu, primary, renderers, config, &taken, state);
        }
    }
    arrange_outputs(gpus, config, state);
    let driven: HashSet<crtc::Handle> = gpus
        .values()
        .flat_map(|gpu| gpu.outputs.iter())
        .filter(|(_, lit)| !lit.dark)
        .map(|(crtc, _)| *crtc)
        .collect();
    log_topology(&mut inner, state);
    if let Some(handover) = inner.handover.as_mut() {
        handover.retain(|crtc| driven.contains(&crtc));
        if handover.awaiting.is_empty() {
            inner.handover = None;
        }
    }
}

/// Start waiting for this run's first frame on every display, when it follows an in-place restart
/// and the wrapper left a descriptor for it. With no display to wait for, the byte goes out at once:
/// there is no picture to keep.
fn arm_handover(inner: &Rc<RefCell<Inner>>) {
    let mut inner = inner.borrow_mut();
    if !inner.following_restart {
        return;
    }
    let Some(fd) = inner.restart_handover else {
        return;
    };
    // Apps this desktop starts must not inherit it.
    // SAFETY: the descriptor is the wrapper's, handed to this process.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
    let awaiting: HashSet<crtc::Handle> = inner
        .gpus
        .values()
        .flat_map(|gpu| gpu.outputs.iter())
        .filter(|(_, lit)| !lit.dark)
        .map(|(crtc, _)| *crtc)
        .collect();
    if awaiting.is_empty() {
        write_handover(fd);
    } else {
        inner.handover = Some(Handover { fd, awaiting });
    }
}

/// The output name of a connector of the card at `path` : the connector's name (`HDMI-A-1`), or
/// `card1/HDMI-A-1` when another GPU's output has it.
fn output_name(path: &Path, connector: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(connector) {
        return connector.to_owned();
    }
    let card = path
        .file_name()
        .map_or_else(|| "card".into(), |name| name.to_string_lossy());
    format!("{card}/{connector}")
}

fn scan_gpu(
    gpu: &mut Gpu,
    primary: DrmNode,
    renderers: &mut Renderers,
    config: &DisplayConfig,
    taken: &HashSet<String>,
    state: &mut State,
) {
    let device = gpu.manager.device();
    let Ok(resources) = device.resource_handles() else {
        tracing::warn!(path = %gpu.path.display(), "DRM resources unreadable");
        return;
    };
    let connected: Vec<connector::Info> = resources
        .connectors()
        .iter()
        .filter_map(|handle| device.get_connector(*handle, false).ok())
        .filter(|info| info.state() == connector::State::Connected)
        .collect();
    let connected_handles: HashSet<connector::Handle> =
        connected.iter().map(connector::Info::handle).collect();

    let gone: Vec<crtc::Handle> = gpu
        .outputs
        .iter()
        .filter(|(_, lit)| !connected_handles.contains(&lit.connector))
        .map(|(crtc, _)| *crtc)
        .collect();
    for crtc in gone {
        if let Some(lit) = gpu.outputs.remove(&crtc) {
            tracing::info!(output = lit.output.name(), "output disconnected");
            state.remove_output(&lit.output);
        }
    }

    let mut used: HashSet<crtc::Handle> = gpu.outputs.keys().copied().collect();
    let lit_connectors: HashSet<connector::Handle> =
        gpu.outputs.values().map(|lit| lit.connector).collect();
    for info in connected
        .iter()
        .filter(|info| !lit_connectors.contains(&info.handle()))
    {
        light_connected(
            gpu, primary, renderers, config, taken, state, &mut used, info,
        );
    }
}

/// Light the connector `info` on a free CRTC and make it an output right of the others.
fn light_connected(
    gpu: &mut Gpu,
    primary: DrmNode,
    renderers: &mut Renderers,
    config: &DisplayConfig,
    taken: &HashSet<String>,
    state: &mut State,
    used: &mut HashSet<crtc::Handle>,
    info: &connector::Info,
) {
    let Ok(resources) = gpu.manager.device().resource_handles() else {
        tracing::warn!(path = %gpu.path.display(), "DRM resources unreadable");
        return;
    };
    let connector_name = format!("{}-{}", info.interface().as_str(), info.interface_id());
    let name = output_name(&gpu.path, &connector_name, taken);
    let modes: Vec<ModeInfo> = info
        .modes()
        .iter()
        .map(|mode| ModeInfo {
            width: mode.size().0,
            height: mode.size().1,
            refresh_mhz: mode.vrefresh().saturating_mul(1000),
            preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
            interlaced: mode.flags().contains(ModeFlags::INTERLACE),
        })
        .collect();
    let Some(mode) = select_mode(&modes, config.modes.get(&name).copied())
        .and_then(|index| info.modes().get(index))
    else {
        tracing::warn!(output = name, "connector advertises no usable mode");
        return;
    };
    let path = gpu.path.clone();
    let attempt = |result| {
        tracing::info!(
            "{}",
            topology::connector_attempt_line(&path, &name, mode.size(), result)
        );
    };
    // A restart adopts the CRTC the connector is already driven from, so the first frame is a
    // flip of the plane that is showing and not a mode set on another one.
    let current = config
        .following_restart
        .then(|| current_crtc(gpu.manager.device(), info.handle()))
        .flatten();
    let Some(crtc) = free_crtc(gpu.manager.device(), &resources, info, used, current) else {
        attempt(topology::ConnectorAttempt::Failed(
            "no free CRTC can drive this connector",
        ));
        return;
    };
    // The person's scale for this connector, else the one its panel's density argues for: a
    // monitor nobody has arranged yet comes up readable instead of at 100% with tiny text.
    let (width, height) = mode.size();
    let scale = config.scales.get(&name).copied().unwrap_or_else(|| {
        crate::output::panel_scale((u32::from(width), u32::from(height)), info.size())
    });
    let lit = light(
        gpu,
        renderers,
        state,
        &Lighting {
            primary,
            info,
            name: &name,
            crtc,
            mode: *mode,
            scale,
        },
    );
    attempt(if lit.is_some() {
        topology::ConnectorAttempt::Lit
    } else {
        topology::ConnectorAttempt::Failed("the modeset was refused")
    });
    if let Some(mut lit) = lit {
        used.insert(crtc);
        // After a restart no warm-up frame was committed, so no vertical blank is owed: this
        // run's first frame is the one that replaces the picture already on the plane.
        if config.following_restart {
            lit.queued = false;
        }
        if let Some(transform) = config.transforms.get(&name) {
            lit.output
                .change_current_state(None, Some(*transform), None, None);
        }
        if config.disabled.contains(&name) {
            // Turned off by the person: known, not shown; its panel goes dark at the next power
            // sync.
            state.disable_output(&name);
        }
        gpu.outputs.insert(crtc, lit);
    }
}

/// Write the topology line when what is driven changed.
fn log_topology(inner: &mut Inner, state: &State) {
    let cards: std::collections::BTreeMap<u64, PathBuf> = inner
        .gpus
        .values()
        .map(|gpu| (gpu.node.dev_id(), gpu.path.clone()))
        .collect();
    let mut driven: Vec<topology::Driven> = inner
        .gpus
        .values()
        .flat_map(|gpu| gpu.outputs.values().map(move |lit| (gpu, lit)))
        .filter(|(_, lit)| !state.disabled_outputs.contains(&lit.output))
        .map(|(gpu, lit)| {
            let mode = lit.output.current_mode();
            let position = lit.output.current_location();
            topology::Driven {
                connector_name: lit.output.name(),
                device: gpu.node.dev_id(),
                size: mode.map_or((0, 0), |mode| (mode.size.w, mode.size.h)),
                refresh_mhz: mode.map_or(0, |mode| mode.refresh),
                logical_position: (position.x, position.y),
                scale: lit.output.current_scale().fractional_scale(),
            }
        })
        .collect();
    driven.sort_by_key(|output| (output.logical_position, output.connector_name.clone()));
    let line = topology::topology_line(&cards, &driven);
    if line != inner.topology {
        tracing::info!("{line}");
        inner.topology = line;
    }
}

/// Place every lit output: where the configuration says, the rest packed left to right in their
/// current order after the configured ones, so an unplugged display leaves no hole for the pointer
/// to get lost in.
fn arrange_outputs(gpus: &HashMap<u64, Gpu>, config: &DisplayConfig, state: &mut State) {
    // Outputs a configuration turned off keep their place for when they come back but take none in
    // the layout.
    let mut lit: Vec<&Output> = gpus
        .values()
        .flat_map(|gpu| gpu.outputs.values())
        .map(|lit| &lit.output)
        .filter(|output| !state.disabled_outputs.contains(output))
        .collect();
    lit.sort_by_key(|output| (output.current_location().x, output.name()));
    let outputs: Vec<(String, i32)> = lit
        .iter()
        .map(|output| (output.name(), logical_width(output)))
        .collect();
    let positions = crate::output::arrange(&outputs, &config.positions);
    for (output, position) in lit.into_iter().zip(positions) {
        if output.current_location() != Point::from(position) {
            output.change_current_state(None, None, None, Some(position.into()));
            state.space.map_output(output, position);
        }
    }
    state.rearrange();
}

/// Drive `info` 's connector from `crtc` in `mode` and make it an output right of the others. A
/// connector to light: its name, the CRTC and mode to drive it with and the scale it starts at. The
/// EDID the display on the connector `connector` of the card `card` reports, read from its sysfs
/// node, which the kernel refreshes on every probe.
fn connector_edid(card: &DrmNode, connector: &str) -> Option<Vec<u8>> {
    let connector = connector
        .rsplit_once('/')
        .map_or(connector, |(_, label)| label);
    let card = card.dev_path()?;
    let card = card.file_name()?.to_str()?;
    std::fs::read(format!("/sys/class/drm/{card}-{connector}/edid")).ok()
}

/// The EDID identity of the monitor on the connector `connector` of the card `card` .
fn monitor_identity(
    card: &DrmNode,
    connector: &str,
) -> Option<settings_store::hardware::MonitorIdentity> {
    tilo_wayland_ext::edid::parse_monitor_identity(&connector_edid(card, connector)?)
}

/// What a display's EDID says of its colour: its primaries, how bright it goes and which transfers
/// it takes. `None` when it says nothing, which is an SDR panel.
fn hdr_display(edid: &[u8]) -> Option<HdrDisplayInfo> {
    let info = tilo_wayland_ext::edid::parse_hdr_display_info(edid);
    (info != HdrDisplayInfo::default_sdr()).then_some(info)
}

/// Whether a display's EDID asks for HDR: a CTA-861 extension carrying the HDR static metadata
/// block. Only a display that says it wants HDR is offered it, since a PQ signal on a panel that
/// does not understand it arrives washed out.
fn edid_wants_hdr(edid: &[u8]) -> bool {
    // The base block is 128 bytes and says how many extension blocks follow.
    let extensions = edid.get(126).copied().unwrap_or(0);
    for index in 0..extensions {
        let start = usize::from(index.saturating_add(1)).saturating_mul(128);
        let Some(block) = edid.get(start..start.saturating_add(128)) else {
            break;
        };
        // A CTA-861 extension: its data block collection runs from byte 4 to its DTD offset.
        if block.first() != Some(&0x02) {
            continue;
        }
        let end = block
            .get(2)
            .map_or(4, |offset| usize::from(*offset))
            .clamp(4, block.len());
        let mut at = 4;
        while at < end {
            let Some(&header) = block.get(at) else {
                break;
            };
            let length = usize::from(header & 0x1f);
            let body = block.get(at.saturating_add(1)..at.saturating_add(1).saturating_add(length));
            // An extended data block whose extended tag is the HDR static metadata block.
            if header >> 5 == 7 && body.and_then(|body| body.first()) == Some(&0x06) {
                return true;
            }
            at = at.saturating_add(1).saturating_add(length);
        }
    }
    false
}

/// The output of the connector `name` (`info`) on the card `card` , named after the monitor on it.
fn new_output(card: &DrmNode, info: &connector::Info, name: &str) -> Output {
    let (mm_w, mm_h) = info.size().unwrap_or((0, 0));
    let identity = monitor_identity(card, name);
    let output = Output::new(
        name.to_owned(),
        PhysicalProperties {
            size: (
                i32::try_from(mm_w).unwrap_or(0),
                i32::try_from(mm_h).unwrap_or(0),
            )
                .into(),
            subpixel: Subpixel::Unknown,
            make: identity
                .as_ref()
                .map_or_else(|| "Unknown".into(), |identity| identity.make.clone()),
            model: identity
                .as_ref()
                .map_or_else(|| name.to_owned(), |identity| identity.model.clone()),
        },
    );
    if let Some(identity) = identity {
        output
            .user_data()
            .insert_if_missing(|| crate::output::Monitor(identity));
    }
    output
}

struct Lighting<'a> {
    /// The render node of the GPU that renders every output.
    primary: DrmNode,
    info: &'a connector::Info,
    name: &'a str,
    crtc: crtc::Handle,
    mode: DrmMode,
    scale: f64,
}

fn light(
    gpu: &mut Gpu,
    renderers: &mut Renderers,
    state: &mut State,
    lighting: &Lighting<'_>,
) -> Option<Lit> {
    let &Lighting {
        primary,
        info,
        name,
        crtc,
        mode,
        scale,
    } = lighting;
    let output = new_output(&gpu.node, info, name);
    let output_mode = OutputMode::from(mode);
    // Right of the others until the placement places it.
    let location = Point::from((next_x(state), 0));
    output.change_current_state(
        Some(output_mode),
        Some(Transform::Normal),
        Some(Scale::Fractional(scale)),
        Some(location),
    );
    for advertised in info.modes() {
        output.add_mode(OutputMode::from(*advertised));
    }
    output.set_preferred(output_mode);
    let mut renderer = renderers
        .single_renderer(&gpu.render)
        .map_err(|error| tracing::warn!(?error, output = name, "no renderer"))
        .ok()?;
    let surface = gpu
        .manager
        .initialize_output::<_, OutputRenderElement<Renderer<'_>>>(
            crtc,
            mode,
            &[info.handle()],
            &output,
            None,
            &mut renderer,
            &DrmOutputRenderElements::default(),
        )
        .map_err(|error| tracing::warn!(?error, output = name, "output not lit"))
        .ok()?;
    let vrr = if surface
        .with_compositor(|compositor| compositor.vrr_supported(info.handle()))
        .is_ok_and(|support| support == VrrSupport::Supported)
    {
        Vrr::Off
    } else {
        Vrr::Unable
    };
    let edid = connector_edid(&gpu.node, name);
    let sink_hdr = edid.as_deref().is_some_and(edid_wants_hdr);
    let hdr_display = edid.as_deref().and_then(hdr_display);
    let hdr_unavailable = sink_hdr
        .then(|| color::hdr_supported(gpu.manager.device(), info.handle()).err())
        .flatten();
    let feedback = if gpu.render == primary {
        renderers
            .single_renderer(&primary)
            .ok()
            .and_then(|renderer| {
                ScanoutFeedback::new(&surface, gpu.alloc, gpu.node, &renderer.dmabuf_formats())
            })
    } else {
        None
    };
    crate::output::advertise(&output, &state.display);
    state.add_output(&output, location);
    state
        .gamma
        .set_size(name, gamma_size(gpu.manager.device(), crtc));
    let interval = refresh_interval(output_mode.refresh);
    tracing::info!(output = name, ?interval, "output lit");
    // Lighting the output is one commit, and it runs in the driver's commit tail: the frame it put
    // up is this output's queued frame until its vblank, which is what proves the link came up. A
    // restart in place commits none: the plane already shows a frame, and none is owed.
    let now = Instant::now();
    Some(Lit {
        output,
        connector: info.handle(),
        modes: info.modes().to_vec(),
        surface,
        queued: true,
        dark: false,
        off_owed: false,
        builtin: matches!(
            info.interface(),
            connector::Interface::EmbeddedDisplayPort
                | connector::Interface::LVDS
                | connector::Interface::DSI
        ),
        wake: Some(Wake {
            check: WakeCheck::new(now, "hotplug", None),
            judged: false,
        }),
        queued_at: now,
        vrr,
        vrr_unavailable: (vrr == Vrr::Unable).then_some(AdaptiveSyncUnavailable::DriverUnsupported),
        sink_hdr,
        hdr_unavailable,
        hdr_display,
        color: LitColor::default(),
        feedback,
        next_frame: now,
        interval,
        pacing: Pacing::default(),
    })
}

/// The advertised mode a request names (see [`crate::output::find_mode`]).
fn drm_mode(modes: &[DrmMode], request: ModeRequest) -> Option<DrmMode> {
    let as_output: Vec<OutputMode> = modes.iter().copied().map(OutputMode::from).collect();
    let wanted = find_mode(&as_output, request)?;
    modes
        .iter()
        .copied()
        .find(|mode| OutputMode::from(*mode) == wanted)
}

fn free_crtc(
    device: &DrmDevice,
    resources: &smithay::reexports::drm::control::ResourceHandles,
    info: &connector::Info,
    used: &HashSet<crtc::Handle>,
    current: Option<crtc::Handle>,
) -> Option<crtc::Handle> {
    let possible: Vec<crtc::Handle> = info
        .encoders()
        .iter()
        .filter_map(|encoder| device.get_encoder(*encoder).ok())
        .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()))
        .collect();
    choose_crtc(&possible, used, current)
}

/// The CRTC to drive a connector from: the one it is already driven from when it can, else the
/// first free one of `possible`. `used` holds the CRTCs this run already drives.
fn choose_crtc(
    possible: &[crtc::Handle],
    used: &HashSet<crtc::Handle>,
    current: Option<crtc::Handle>,
) -> Option<crtc::Handle> {
    current
        .filter(|crtc| possible.contains(crtc) && !used.contains(crtc))
        .or_else(|| possible.iter().copied().find(|crtc| !used.contains(crtc)))
}

/// The CRTC `connector` is already driven from, if it is on one: its `CRTC_ID` property.
fn current_crtc(device: &DrmDevice, connector: connector::Handle) -> Option<crtc::Handle> {
    let properties = device.get_properties(connector).ok()?;
    let (ids, values) = properties.as_props_and_values();
    ids.iter().zip(values.iter()).find_map(|(&id, &value)| {
        let info = device.get_property(id).ok()?;
        if info.name().to_bytes() != b"CRTC_ID" {
            return None;
        }
        match info.value_type().convert_value(value) {
            property::Value::CRTC(crtc) => crtc,
            _ => None,
        }
    })
}

/// Where the next output goes: right of every output already laid out.
fn next_x(state: &State) -> i32 {
    state
        .output_geometries()
        .iter()
        .map(|geometry| geometry.loc.x.saturating_add(geometry.size.w))
        .max()
        .unwrap_or(0)
}

/// The logical size absolute pointer devices map onto: the first output.
fn pointer_extent(state: &State) -> smithay::utils::Size<i32, smithay::utils::Logical> {
    state
        .output_geometries()
        .first()
        .map_or_else(|| (1, 1).into(), |geometry| geometry.size)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handover pipe, as the wrapper makes one: the read end a keeper holds, the write end the
    /// desktop that follows says its first frame is up on.
    fn handover_pipe() -> (RawFd, RawFd) {
        let mut fds = [0; 2];
        // SAFETY: a pipe of two descriptors; the test owns both.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    }

    /// Whether the handover took a byte, taking it: one byte per desktop, and none twice.
    fn took_handover_byte(read: RawFd) -> bool {
        let mut poll = libc::pollfd {
            fd: read,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one descriptor, no timeout.
        if unsafe { libc::poll(&raw mut poll, 1, 0) } <= 0 {
            return false;
        }
        let mut byte = 0u8;
        // SAFETY: one byte into a live buffer.
        unsafe { libc::read(read, std::ptr::addr_of_mut!(byte).cast(), 1) > 0 }
    }

    tilo_test_env::scenario! {
        /// The backend's own small decisions.
        fn the_backend_allows_variable_refresh_retries_a_busy_crtc_and_names_connectors;

        phase variable_refresh_follows_a_fullscreen_window_where_allowed_and_capable;
        {
            assert!(vrr_wanted(true, true, true));
            assert!(
                !vrr_wanted(true, true, false),
                "the desktop keeps a fixed rate"
            );
            assert!(!vrr_wanted(true, false, true), "the person turned it off");
            assert!(!vrr_wanted(false, true, true), "the display cannot");
        }

        phase a_crtc_that_is_still_committing_is_asked_again_later_not_failed;
        {
            for busy in [
                libc::EBUSY,
                libc::EAGAIN,
                libc::EINTR,
                libc::EACCES,
                libc::EPERM,
            ] {
                assert!(
                    retry_later(&std::io::Error::from_raw_os_error(busy)),
                    "{busy} is the crtc holding the commit before this one"
                );
            }
            for refused in [libc::EINVAL, libc::ENODEV, libc::EIO] {
                assert!(
                    !retry_later(&std::io::Error::from_raw_os_error(refused)),
                    "{refused} is the crtc refusing the frame for good"
                );
            }
        }

        phase a_connector_name_another_gpu_has_is_qualified_by_its_card;
        {
            let taken = HashSet::from(["HDMI-A-1".to_owned()]);
            let card = Path::new("/dev/dri/card1");
            assert_eq!(output_name(card, "DP-1", &taken), "DP-1");
            assert_eq!(output_name(card, "HDMI-A-1", &taken), "card1/HDMI-A-1");
        }
    }

    tilo_test_env::scenario! {
        /// What a desktop restarting in place hands on, and what a teardown leaves alone.
        fn a_restart_keeps_the_last_picture_until_the_desktop_that_follows_shows_its_own;

        phase only_an_in_place_restart_with_the_logins_handover_keeps_the_picture;
        {
            assert!(keeps_picture(true, Some(5)), "the wrapper asked to restart");
            assert!(
                !keeps_picture(true, None),
                "a restart nobody opened a handover for cannot say when to let go"
            );
            assert!(
                !keeps_picture(false, Some(5)),
                "a logout takes the displays down with the login"
            );
        }

        phase a_restart_drives_each_connector_from_the_crtc_it_already_uses;
        {
            let crtc = |raw: u32| smithay::reexports::drm::control::from_u32(raw).expect("a crtc");
            let possible = [crtc(1), crtc(2)];
            let none = HashSet::new();
            // The mode already runs on crtc 2: the first frame is a flip of its plane, not a mode
            // set on crtc 1.
            assert_eq!(
                choose_crtc(&possible, &none, Some(crtc(2))),
                Some(crtc(2)),
                "the current crtc is adopted"
            );
            assert_eq!(
                choose_crtc(&possible, &none, Some(crtc(9))),
                Some(crtc(1)),
                "a crtc this connector cannot use is no current one"
            );
            assert_eq!(
                choose_crtc(&possible, &HashSet::from([crtc(2)]), Some(crtc(2))),
                Some(crtc(1)),
                "a crtc another connector already took is not adopted"
            );
            assert_eq!(
                choose_crtc(&possible, &HashSet::from([crtc(1), crtc(2)]), Some(crtc(2))),
                None,
                "no crtc left is no output"
            );
            assert_eq!(
                choose_crtc(&possible, &none, None),
                Some(crtc(1)),
                "a fresh login takes the first free crtc"
            );
        }

        phase the_new_desktop_lets_the_old_picture_go_once_every_display_shows_its_own_frame;
        {
            let (read, write) = handover_pipe();
            let crtc = |raw: u32| smithay::reexports::drm::control::from_u32(raw).expect("a crtc");
            let mut handover = Handover {
                fd: write,
                awaiting: HashSet::from([crtc(1), crtc(2)]),
            };
            handover.presented(crtc(1));
            assert!(!took_handover_byte(read), "one display is still owed");
            handover.presented(crtc(1));
            assert!(
                !took_handover_byte(read),
                "the same display twice is not the other one"
            );
            handover.presented(crtc(2));
            assert!(took_handover_byte(read), "both displays show this run");
            handover.presented(crtc(2));
            assert!(
                !took_handover_byte(read),
                "the old picture is let go once"
            );
        }

        phase a_display_that_goes_dark_or_away_is_no_longer_waited_for;
        {
            let (read, write) = handover_pipe();
            let crtc = |raw: u32| smithay::reexports::drm::control::from_u32(raw).expect("a crtc");
            let mut handover = Handover {
                fd: write,
                awaiting: HashSet::from([crtc(1), crtc(2)]),
            };
            handover.retain(|crtc| crtc == smithay::reexports::drm::control::from_u32(1).unwrap());
            assert!(!took_handover_byte(read), "one display is still owed");
            handover.presented(crtc(1));
            assert!(took_handover_byte(read), "the last one showed its frame");

            let (read, write) = handover_pipe();
            let mut handover = Handover {
                fd: write,
                awaiting: HashSet::from([crtc(1)]),
            };
            handover.retain(|_| false);
            assert!(
                took_handover_byte(read),
                "nothing is left to show a frame: the old picture need not stay"
            );
        }

        phase a_keeper_keeps_only_the_devices_and_the_handover_it_was_given;
        {
            let keep = [7, 9];
            assert!(keeper_keeps(7, &keep));
            assert!(keeper_keeps(9, &keep));
            assert!(
                !keeper_keeps(1, &keep),
                "the display socket and the recorder's pipe belong to the run that ends"
            );
        }

        phase a_byte_a_run_before_wrote_is_not_taken_for_this_runs_first_frame;
        {
            let (read, write) = handover_pipe();
            assert_eq!(unsafe { libc::write(write, b"1".as_ptr().cast(), 1) }, 1);
            assert!(took_handover_byte(read), "the stale byte waits");
            // The same byte is put back, and draining leaves nothing for the next keeper.
            assert_eq!(unsafe { libc::write(write, b"1".as_ptr().cast(), 1) }, 1);
            drain_handover(read);
            assert!(!took_handover_byte(read), "the handover starts empty");
        }
    }
}
