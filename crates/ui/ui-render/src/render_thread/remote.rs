//! The remote renderer: a window's frames drawn by the workspace's render service instead of a GPU in
//! this process. The render worker's contract is unchanged — the main thread still lays out, records
//! each frame as a vello [`Scene`] and sends it with its damage through [`RenderThreadHandle`] — so app
//! code does not change. When the service goes away (it crashed, or the workspace moved to another
//! one), the window keeps showing its last frame, the worker asks for a new channel and the next frame
//! is a whole one: the toolkit always has the full scene.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};

use tilo_lock::MutexRecover as _;
use tilo_render_protocol::channel::{Channel, ChannelError, Received};
use tilo_render_protocol::control::{
    AlphaType, AppMessage, BufferKind, DmabufFormat, ImageFormat, Refusal, ServiceMessage,
};
use tilo_render_protocol::frame::{Backdrop, FrameWriter, Rect as WireRect, ScrollCopy};
use tilo_render_protocol::scene::ResourceIds;
use tilo_render_protocol::shm::{RingWriter, sealed_blob};
use tilo_render_protocol::{FontId, ImageId, LayerId, PROTOCOL_VERSION, SurfaceId, WireError};
use vello::Scene;
use vello::kurbo::Rect;
use vello::peniko::{FontData, ImageData, WeakBlob};
use winit::platform::wayland::{
    ClientBuffer, ClientBufferSource, WaylandPresentation, WindowExtWayland as _,
};
use winit::window::Window;

use super::{
    BufferPool, FrameOutcome, PresentHook, RenderRequest, RenderThreadHandle, notify_buffer_waiter,
    notify_render_completion,
};

const INITIAL_RING: usize = 4 << 20;

const SURFACE: SurfaceId = SurfaceId(1);

/// DRM's linear modifier: the service hands out linear buffers only.
const DRM_FORMAT_MOD_LINEAR: u64 = 0;

const SWEEP_EVERY: u64 = 64;

/// Whether this process draws through a render service: the launcher handed it a broker connection, or
/// (outside a sandbox) it was pointed at the broker's socket.
pub fn requested() -> bool {
    static REQUESTED: OnceLock<bool> = OnceLock::new();
    *REQUESTED.get_or_init(|| {
        let local = std::env::var("TILO_RENDER").is_ok_and(|mode| mode == "local");
        let wanted = !local
            && (std::env::var_os(tilo_render_protocol::broker::FD_ENV).is_some()
                || std::env::var_os(tilo_render_protocol::broker::SOCKET_ENV).is_some());
        if wanted {
            tilo_ui_base::text_render::font_origins::mark_active();
        }
        wanted
    })
}

/// Uploads shared by every window's connection: one sealed memfd per image or font, sent to each
/// connection that draws it, closed once the app drops the image.
fn uploads() -> &'static Mutex<HashMap<u64, (Arc<OwnedFd>, WeakBlob<u8>)>> {
    static UPLOADS: OnceLock<Mutex<HashMap<u64, (Arc<OwnedFd>, WeakBlob<u8>)>>> = OnceLock::new();
    UPLOADS.get_or_init(Mutex::default)
}

fn upload(data: &vello::peniko::Blob<u8>, bytes: &[u8]) -> io::Result<Arc<OwnedFd>> {
    let mut uploads = uploads().lock_recover();
    if let Some((fd, _)) = uploads.get(&data.id()) {
        return Ok(fd.clone());
    }
    let fd = Arc::new(sealed_blob("tilo-render-upload", bytes)?);
    uploads.insert(data.id(), (fd.clone(), data.downgrade()));
    Ok(fd)
}

fn broker() -> Option<&'static Mutex<OwnedFd>> {
    static BROKER: OnceLock<Option<Mutex<OwnedFd>>> = OnceLock::new();
    BROKER
        .get_or_init(|| {
            if let Some(fd) = std::env::var(tilo_render_protocol::broker::FD_ENV)
                .ok()
                .and_then(|fd| fd.parse::<i32>().ok())
                .filter(|fd| *fd > 2)
            {
                // SAFETY: the launcher placed the broker connection at this
                // descriptor for this process, and nothing else takes it.
                return Some(Mutex::new(unsafe { OwnedFd::from_raw_fd(fd) }));
            }
            let path = std::env::var_os(tilo_render_protocol::broker::SOCKET_ENV)?;
            let mut stream = tilo_files::native::socket::connect(Path::new(&path)).ok()?;
            let app_id = std::env::var("TILO_PACKAGE_ID").unwrap_or_else(|_| {
                std::env::args()
                    .next()
                    .unwrap_or_default()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            });
            tilo_render_protocol::broker::write_handshake(&mut stream, &app_id, None).ok()?;
            Some(Mutex::new(OwnedFd::from(stream)))
        })
        .as_ref()
}

struct Session {
    channel: Arc<Channel>,
    ring: RingWriter,
    max_ring: usize,
    font_roots: Vec<PathBuf>,
    /// The catalog files the service has, by pinned SHA-256.
    catalog: HashSet<String>,
    fonts: HashMap<u64, FontId>,
    images: HashMap<u64, (ImageId, WeakBlob<u8>)>,
    next_font: u32,
    next_image: u32,
}

impl Session {
    fn connect() -> Result<Self, String> {
        tilo_startup_metrics::mark("remote-render-connect-start");
        let broker = broker().ok_or("no render broker")?;
        let channel = {
            let broker = broker.lock_recover();
            tilo_render_protocol::broker::request_channel(broker.as_fd())
                .map_err(|error| format!("render broker: {error}"))?
        };
        let ring = RingWriter::create(INITIAL_RING).map_err(|error| format!("ring: {error}"))?;
        channel
            .send(
                &AppMessage::Hello {
                    version: PROTOCOL_VERSION,
                },
                &[ring.fd()],
            )
            .map_err(|error| format!("render service: {error}"))?;
        let welcome = channel
            .recv::<ServiceMessage>()
            .map_err(|error| format!("render service: {error}"))?;
        let ServiceMessage::Welcome {
            limits,
            catalog,
            font_roots,
            renderer,
            ..
        } = welcome.message
        else {
            return Err("the render service did not welcome this app".to_owned());
        };
        tilo_startup_metrics::mark("remote-render-connect-done");
        DRAWS_ON_CPU.store(renderer.device_type == "Cpu", Ordering::Relaxed);
        tilo_ui_base::diag!(
            "{} window adapter {:?} type={} backend={} driver={:?} via=render-service",
            tilo_ui_base::gpu::ADAPTER_LINE_PREFIX,
            renderer.name,
            renderer.device_type,
            renderer.backend,
            renderer.driver
        );
        Ok(Self {
            channel: Arc::new(channel),
            ring,
            max_ring: limits.ring_bytes as usize,
            font_roots: font_roots.into_iter().map(PathBuf::from).collect(),
            catalog: catalog.into_iter().collect(),
            fonts: HashMap::new(),
            images: HashMap::new(),
            next_font: 0,
            next_image: 0,
        })
    }

    fn send(
        &self,
        message: &AppMessage,
        fds: &[std::os::fd::BorrowedFd<'_>],
    ) -> Result<(), WireError> {
        self.channel
            .send(message, fds)
            .map_err(|_| WireError::Malformed("the render service is gone"))
    }

    fn sweep(&mut self) {
        let dead: Vec<(u64, ImageId)> = self
            .images
            .iter()
            .filter(|(_, (_, weak))| weak.upgrade().is_none())
            .map(|(blob, (id, _))| (*blob, *id))
            .collect();
        for (blob, id) in dead {
            self.images.remove(&blob);
            let _ = self.send(&AppMessage::DropImage { image: id }, &[]);
        }
        uploads()
            .lock_recover()
            .retain(|_, (_, weak)| weak.upgrade().is_some());
    }

    /// Make the ring hold `len` bytes, replacing it when a frame outgrew it.
    fn fit_ring(&mut self, len: usize) -> Result<(), Lost> {
        if len <= self.ring.len() {
            return Ok(());
        }
        let wanted = len
            .checked_next_power_of_two()
            .filter(|wanted| *wanted <= self.max_ring)
            .ok_or_else(|| {
                Lost::Failed(format!(
                    "a {len}-byte frame is over the service's ring limit"
                ))
            })?
            .max(INITIAL_RING);
        let ring =
            RingWriter::create(wanted).map_err(|error| Lost::Failed(format!("ring: {error}")))?;
        self.send(&AppMessage::Ring, &[ring.fd()])
            .map_err(|error| Lost::Disconnected(error.to_string()))?;
        self.ring = ring;
        Ok(())
    }
}

impl ResourceIds for Session {
    fn font(&mut self, font: &FontData) -> Result<FontId, WireError> {
        if let Some(id) = self.fonts.get(&font.data.id()) {
            return Ok(*id);
        }
        let id = FontId(self.next_font);
        self.next_font = self.next_font.wrapping_add(1);
        let file = tilo_ui_base::text_render::font_origins::font_file(font);
        let catalog = file
            .as_deref()
            .and_then(tilo_ui_base::font_catalog::catalog_digest)
            .filter(|digest| self.catalog.contains(*digest));
        if let Some(sha256) = catalog {
            self.send(
                &AppMessage::RegisterCatalogFont {
                    font: id,
                    sha256: sha256.to_owned(),
                    index: font.index,
                },
                &[],
            )?;
        } else if let Some(path) =
            file.filter(|path| self.font_roots.iter().any(|root| path.starts_with(root)))
        {
            self.send(
                &AppMessage::RegisterFontFile {
                    font: id,
                    path: path.display().to_string(),
                    index: font.index,
                },
                &[],
            )?;
        } else {
            let fd = upload(&font.data, font.data.data())
                .map_err(|_| WireError::Malformed("font upload"))?;
            self.send(
                &AppMessage::RegisterFontData {
                    font: id,
                    index: font.index,
                },
                &[fd.as_fd()],
            )?;
        }
        self.fonts.insert(font.data.id(), id);
        Ok(id)
    }

    fn image(&mut self, image: &ImageData) -> Result<ImageId, WireError> {
        if let Some((id, _)) = self.images.get(&image.data.id()) {
            return Ok(*id);
        }
        let id = ImageId(self.next_image);
        self.next_image = self.next_image.wrapping_add(1);
        let length = image
            .format
            .size_in_bytes(image.width, image.height)
            .ok_or(WireError::Overflow)?;
        let pixels = image.data.data();
        let zeros;
        let bytes = if let Some(bytes) = pixels.get(..length) {
            bytes
        } else {
            zeros = vec![0_u8; length];
            &zeros
        };
        let fd = upload(&image.data, bytes).map_err(|_| WireError::Malformed("image upload"))?;
        self.send(
            &AppMessage::RegisterImage {
                image: id,
                width: image.width,
                height: image.height,
                format: if matches!(image.format, vello::peniko::ImageFormat::Bgra8) {
                    ImageFormat::Bgra8
                } else {
                    ImageFormat::Rgba8
                },
                alpha: match image.alpha_type {
                    vello::peniko::ImageAlphaType::AlphaPremultiplied => AlphaType::Premultiplied,
                    vello::peniko::ImageAlphaType::Alpha => AlphaType::Straight,
                },
            },
            &[fd.as_fd()],
        )?;
        self.images
            .insert(image.data.id(), (id, image.data.downgrade()));
        Ok(id)
    }
}

/// Whether the render service said it draws this process's frames on the CPU: a software adapter,
/// or none.
pub static DRAWS_ON_CPU: AtomicBool = AtomicBool::new(false);

fn prepared() -> &'static Mutex<Option<Receiver<Result<Session, String>>>> {
    static PREPARED: OnceLock<Mutex<Option<Receiver<Result<Session, String>>>>> = OnceLock::new();
    PREPARED.get_or_init(Mutex::default)
}

/// Connect to the service on a thread of its own from process start, so the first window's first frame
/// finds the channel open.
pub fn prepare() {
    let (sender, receiver) = mpsc::channel();
    if tilo_rt::spawn_thread("remote-render-connect", move || {
        let _ = sender.send(Session::connect());
    })
    .is_ok()
    {
        *prepared().lock_recover() = Some(receiver);
    }
}

fn take_session() -> Result<Session, String> {
    let preparation = prepared().lock_recover().take();
    match preparation.map(|receiver| receiver.recv()) {
        Some(Ok(Ok(session))) => Ok(session),
        _ => Session::connect(),
    }
}

/// Where buffer releases and presentation feedback go: the current channel, replaced when the worker
/// reconnects. Each channel is an epoch: a buffer of an earlier service, released late, must not free a
/// buffer of the same number on the new one while the app still shows it.
#[derive(Default)]
struct Sink {
    channel: Mutex<(u64, Option<Arc<Channel>>)>,
    stopped: AtomicBool,
}

impl Sink {
    fn epoch(&self) -> u64 {
        self.channel.lock_recover().0
    }

    fn replace(&self, channel: Arc<Channel>) {
        let mut current = self.channel.lock_recover();
        current.0 = current.0.wrapping_add(1);
        // A channel opened while the window was being stopped is shut at
        // once, under the lock `stop` takes, so no reconnect outlives it.
        if self.stopped.load(Ordering::Acquire) {
            let _ = channel.shut_down();
        }
        current.1 = Some(channel);
    }

    /// End the worker's wait on the service.
    fn stop(&self) {
        let current = self.channel.lock_recover();
        self.stopped.store(true, Ordering::Release);
        if let Some(channel) = &current.1 {
            let _ = channel.shut_down();
        }
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn send(&self, epoch: u64, message: &AppMessage) {
        let channel = {
            let current = self.channel.lock_recover();
            (current.0 == epoch).then(|| current.1.clone()).flatten()
        };
        if let Some(channel) = channel {
            let _ = channel.send(message, &[]);
        }
    }
}

struct Buffers {
    generation: u32,
    list: Vec<ClientBuffer>,
}

/// A render worker that draws through the workspace's render service, with the same handle the
/// in-process one has. # Errors When the worker thread cannot start.
#[allow(
    clippy::disallowed_methods,
    reason = "native host runner: the remote render worker is a dedicated thread"
)]
pub fn spawn(
    window: Arc<Window>,
    transparent: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<RenderThreadHandle, String> {
    let (req_tx, rx) = mpsc::sync_channel::<RenderRequest>(1);
    let (pool_tx, pool_rx) = mpsc::sync_channel(2);
    let (outcome_tx, frame_complete) = mpsc::sync_channel::<FrameOutcome>(8);
    let waiting = Arc::new(AtomicBool::new(false));
    let full_repaint = Arc::new(AtomicBool::new(false));
    let buffers = BufferPool::new(pool_rx, waiting.clone());
    let _ = pool_tx.send((Scene::new(), Vec::with_capacity(8)));
    let _ = pool_tx.send((Scene::new(), Vec::with_capacity(8)));
    let worker = Worker {
        window,
        opaque: !transparent,
        wake,
        waiting,
        full_repaint: full_repaint.clone(),
        pool_tx,
        outcome_tx,
        sink: Arc::new(Sink::default()),
        buffers: None,
        retired: None,
        sequence: 0,
        first_presented: false,
    };
    // Opened here, so a session without a render service falls back to the
    // in-process renderer (`create_window_render`); the launch connected
    // while the app constructed, so this rarely waits.
    let session = worker.open()?;
    let sink = worker.sink.clone();
    let join = tilo_rt::spawn_thread("ui-render-remote", move || {
        tilo_startup_metrics::mark("render-worker-start");
        tilo_rt::mark_ui_thread();
        worker.run(session, &rx);
        None
    })
    .map_err(|error| format!("could not spawn the remote render thread: {error}"))?;
    Ok(RenderThreadHandle {
        render_tx: req_tx,
        buffers,
        frame_complete,
        retry: super::retry::RenderRetryState::default(),
        full_repaint,
        // The render service opens its device as this process would.
        texture_limit: Arc::new(std::sync::atomic::AtomicU32::new(
            tilo_ui_base::gpu::requested_texture_limit(),
        )),
        join: Some(join),
        interrupt: Some(Box::new(move || sink.stop())),
    })
}

struct FrameJob<'a> {
    scene: &'a Scene,
    width: u32,
    height: u32,
    base_color: [f32; 4],
    damage: &'a [Rect],
    copies: &'a [tilo_ui_base::scroll_copy::DeviceCopy],
    full: bool,
    /// The scene holds only what `damage` needs (`tilo_ui_base::draw_cull`): the service refuses it
    /// rather than draw more of it.
    partial: bool,
    backdrop: &'a tilo_ui_base::part_paint::backdrop::BackdropFrame,
}

enum Lost {
    Disconnected(String),
    /// This frame cannot be drawn (an encoding or ring failure).
    Failed(String),
}

struct Worker {
    window: Arc<Window>,
    opaque: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
    waiting: Arc<AtomicBool>,
    full_repaint: Arc<AtomicBool>,
    pool_tx: SyncSender<(Scene, Vec<Rect>)>,
    outcome_tx: SyncSender<FrameOutcome>,
    sink: Arc<Sink>,
    buffers: Option<Buffers>,
    /// The previous buffers, kept until a buffer of the new ones is on screen: destroying an attached
    /// buffer would blank the window.
    retired: Option<Buffers>,
    sequence: u64,
    first_presented: bool,
}

impl Worker {
    fn run(mut self, session: Session, rx: &Receiver<RenderRequest>) {
        let mut session = Some(session);
        let mut hooks: Vec<PresentHook> = Vec::new();
        while let Ok(request) = rx.recv() {
            let RenderRequest::Frame {
                mut scene,
                width,
                height,
                base_color,
                mut damage_regions,
                scroll_copies,
                full_redraw,
                partial,
                backdrop,
                on_present,
                ..
            } = request
            else {
                break;
            };
            hooks.extend(on_present);
            let job = FrameJob {
                scene: &scene,
                width,
                height,
                base_color: base_color.components,
                damage: &damage_regions,
                copies: &scroll_copies,
                full: full_redraw,
                partial,
                backdrop: &backdrop,
            };
            let outcome = if let Some(live) = session.as_mut() {
                match self.frame(live, &job) {
                    Ok(outcome) => outcome,
                    Err(Lost::Failed(reason)) => {
                        tracing::error!(%reason, "frame not sent to the render service");
                        FrameOutcome::Skipped
                    }
                    Err(Lost::Disconnected(_)) if self.sink.stopped() => {
                        session = None;
                        FrameOutcome::Skipped
                    }
                    Err(Lost::Disconnected(reason)) => {
                        tracing::warn!(%reason, "render service gone; reconnecting");
                        session = self.open().ok();
                        self.repaint();
                        FrameOutcome::Skipped
                    }
                }
            } else if self.sink.stopped() {
                FrameOutcome::Skipped
            } else {
                session = self.open().ok();
                self.repaint();
                FrameOutcome::Skipped
            };
            if outcome == FrameOutcome::Presented && !hooks.is_empty() {
                let presented = crate::time::wall();
                for hook in std::mem::take(&mut hooks) {
                    hook(presented);
                }
            }
            scene.reset();
            damage_regions.clear();
            let _ = self.pool_tx.send((scene, damage_regions));
            let _ = self.outcome_tx.send(outcome);
            notify_render_completion(&self.waiting, self.wake.as_ref(), outcome);
        }
        drop(self.pool_tx);
        notify_buffer_waiter(&self.waiting, self.wake.as_ref());
    }

    fn open(&self) -> Result<Session, String> {
        // The channel the process opened as it started may be gone by the time its window opens:
        // the broker moves an app whose workspace changed hands to the service that draws it
        // now, and closes the channel it had. A channel asked for now reaches that service, and
        // drawing in this process (seconds of setting a device up) is left for a broker that
        // answers none.
        match self.surface_on(take_session()?) {
            Ok(session) => Ok(session),
            Err(gone) => {
                tracing::info!(%gone, "the render channel opened at start is gone; asking again");
                self.surface_on(Session::connect()?)
            }
        }
    }

    /// Ask `session`'s service for the window's surface.
    fn surface_on(&self, session: Session) -> Result<Session, String> {
        let formats = self
            .window
            .client_buffer_formats()
            .into_iter()
            .filter(|(_, modifier)| *modifier == DRM_FORMAT_MOD_LINEAR)
            .map(|(fourcc, modifier)| DmabufFormat { fourcc, modifier })
            .collect();
        session
            .send(
                &AppMessage::CreateSurface {
                    surface: SURFACE,
                    opaque: self.opaque,
                    formats,
                },
                &[],
            )
            .map_err(|error| error.to_string())?;
        self.sink.replace(session.channel.clone());
        Ok(session)
    }

    /// The next frame must be whole: what the service had is gone.
    fn repaint(&self) {
        self.full_repaint.store(true, Ordering::SeqCst);
        (self.wake)();
    }

    fn frame(&mut self, session: &mut Session, job: &FrameJob<'_>) -> Result<FrameOutcome, Lost> {
        self.sequence = self.sequence.wrapping_add(1);
        let sequence = self.sequence;
        if sequence.is_multiple_of(SWEEP_EVERY) {
            session.sweep();
        }
        let record =
            encode(session, job, sequence).map_err(|error| Lost::Failed(error.to_string()))?;
        session.fit_ring(record.len())?;
        let offset = session
            .ring
            .write(sequence, &record)
            .ok_or_else(|| Lost::Failed("the ring is too small".to_owned()))?;
        if sequence == 1 {
            tilo_startup_metrics::mark("remote-render-first-frame-sent");
        }
        session
            .channel
            .send(
                &AppMessage::Frame {
                    sequence,
                    offset: offset as u64,
                    len: u32::try_from(record.len())
                        .map_err(|_| Lost::Failed("frame size".to_owned()))?,
                },
                &[],
            )
            .map_err(|error| Lost::Disconnected(error.to_string()))?;
        loop {
            let Received { message, fds } = match session.channel.recv::<ServiceMessage>() {
                Ok(received) => received,
                Err(ChannelError::Closed) => {
                    return Err(Lost::Disconnected("the channel closed".to_owned()));
                }
                Err(error) => return Err(Lost::Disconnected(error.to_string())),
            };
            match message {
                ServiceMessage::Buffers {
                    generation,
                    width,
                    height,
                    kind,
                    planes,
                    ..
                } => self.take_buffers(generation, (width, height), kind, &planes, &fds),
                ServiceMessage::FrameReady {
                    sequence: ready,
                    generation,
                    buffer,
                    damage,
                    ..
                } if ready == sequence => {
                    session.ring.release(sequence);
                    return Ok(self.attach(generation, buffer, &damage, sequence));
                }
                ServiceMessage::FrameDropped {
                    sequence: dropped,
                    why,
                } if dropped == sequence => {
                    session.ring.release(sequence);
                    return Ok(self.dropped(&why));
                }
                ServiceMessage::Refused { why } => refused_registration(&why),
                other => tracing::debug!(?other, "unexpected render service message"),
            }
        }
    }

    fn take_buffers(
        &mut self,
        generation: u32,
        (width, height): (u32, u32),
        kind: BufferKind,
        planes: &[tilo_render_protocol::control::Plane],
        fds: &[OwnedFd],
    ) {
        let mut list = Vec::with_capacity(fds.len());
        for (index, (fd, plane)) in fds.iter().zip(planes).enumerate() {
            let (Ok(width), Ok(height), Ok(index)) = (
                i32::try_from(width),
                i32::try_from(height),
                u32::try_from(index),
            ) else {
                return;
            };
            let source = match kind {
                BufferKind::Dmabuf(format) => ClientBufferSource::Dmabuf {
                    fd: fd.as_fd(),
                    width,
                    height,
                    fourcc: format.fourcc,
                    modifier: format.modifier,
                    offset: plane.offset,
                    stride: plane.stride,
                },
                BufferKind::Shm { format } => ClientBufferSource::Shm {
                    fd: fd.as_fd(),
                    width,
                    height,
                    format,
                    offset: i32::try_from(plane.offset).unwrap_or(0),
                    stride: i32::try_from(plane.stride).unwrap_or(0),
                },
            };
            let sink = Arc::downgrade(&self.sink);
            let epoch = self.sink.epoch();
            let released = Box::new(move || {
                if let Some(sink) = sink.upgrade() {
                    sink.send(
                        epoch,
                        &AppMessage::Released {
                            surface: SURFACE,
                            generation,
                            buffer: index,
                        },
                    );
                }
            });
            let Some(buffer) = self.window.create_client_buffer(source, released) else {
                tracing::error!(
                    ?kind,
                    "the compositor takes none of the render service's buffers"
                );
                return;
            };
            list.push(buffer);
        }
        self.retired = self.buffers.replace(Buffers { generation, list });
    }

    fn attach(
        &mut self,
        generation: u32,
        buffer: u32,
        damage: &[[i32; 4]],
        sequence: u64,
    ) -> FrameOutcome {
        let Some(buffers) = self
            .buffers
            .as_ref()
            .filter(|set| set.generation == generation)
        else {
            return FrameOutcome::Skipped;
        };
        let Some(buffer) = buffers.list.get(buffer as usize) else {
            return FrameOutcome::Skipped;
        };
        let damage: Vec<(i32, i32, i32, i32)> = damage
            .iter()
            .map(|[x, y, width, height]| (*x, *y, *width, *height))
            .collect();
        let sink = Arc::downgrade(&self.sink);
        let epoch = self.sink.epoch();
        let observer: winit::platform::wayland::WaylandPresentationObserver =
            Box::new(move |presentation: WaylandPresentation| {
                let Some(sink) = sink.upgrade() else {
                    return;
                };
                let message = match presentation {
                    WaylandPresentation::Presented {
                        timestamp, refresh, ..
                    } => AppMessage::Presented {
                        surface: SURFACE,
                        sequence,
                        presented_ns: u64::try_from(timestamp.as_nanos()).unwrap_or(u64::MAX),
                        refresh_ns: u64::try_from(refresh.as_nanos()).unwrap_or(u64::MAX),
                        discarded: false,
                    },
                    WaylandPresentation::Discarded => AppMessage::Presented {
                        surface: SURFACE,
                        sequence,
                        presented_ns: 0,
                        refresh_ns: 0,
                        discarded: true,
                    },
                };
                sink.send(epoch, &message);
            });
        self.window
            .attach_client_buffer(buffer, &damage, Some(observer));
        drop(self.retired.take());
        if !self.first_presented {
            self.first_presented = true;
            tilo_startup_metrics::mark("first-frame-presented");
            tilo_startup_metrics::own_first_present();
            // The first frame is drawn, so the process may now find the system's fonts: the scan
            // parses every installed face, and the window no longer waits on it.
            tilo_ui_base::font_catalog::find_system_fonts_after_first_frame();
            tilo_startup_metrics::dump();
            if let Some(line) = tilo_startup_metrics::summary_line(&super::startup_app_name()) {
                tilo_ui_base::diag!("{line}");
            }
            tilo_startup_metrics::close_startup();
        }
        FrameOutcome::Presented
    }

    fn dropped(&self, why: &Refusal) -> FrameOutcome {
        match why {
            // A frame drawn for its damage alone that the service would have drawn whole: the
            // next frame is drawn whole, as a local worker asks for one.
            Refusal::Throttled | Refusal::DamageOnly => {}
            Refusal::RenderFailed(reason) => {
                tracing::warn!(%reason, "the render service could not draw a frame");
            }
            Refusal::Invalid(reason) | Refusal::OverLimit(reason) => {
                tracing::error!(%reason, "the render service refused a frame");
            }
        }
        // The dropped frame's damage never reached the service's target, so
        // a later frame that repaints only its own damage would leave this
        // one's regions stale on screen: the next frame is whole.
        self.full_repaint.store(true, Ordering::SeqCst);
        if wake_after_drop(why) {
            (self.wake)();
        }
        FrameOutcome::Skipped
    }
}

/// The service refused a font or image this app registered. Every frame that draws it names a
/// resource the service never took, so each would be refused in turn and the window would show
/// nothing, for good: an app over its limits is broken, and stops here with the reason.
#[allow(
    clippy::panic,
    reason = "a refused registration leaves every later frame undrawable; the app stops naming \
              why rather than showing an empty window forever"
)]
fn refused_registration(why: &Refusal) -> ! {
    tracing::error!(
        ?why,
        "the render service refused a font or image this app registered"
    );
    panic!("the render service refused a font or image this app registered: {why:?}");
}

/// Whether a frame the service dropped is drawn again at once, whole.
fn wake_after_drop(why: &Refusal) -> bool {
    match why {
        Refusal::Throttled | Refusal::RenderFailed(_) | Refusal::DamageOnly => true,
        Refusal::Invalid(_) | Refusal::OverLimit(_) => false,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "pixel rectangles of a surface; the service checks the range"
)]
fn wire_rect(rect: Rect) -> WireRect {
    WireRect {
        x0: rect.x0 as f32,
        y0: rect.y0 as f32,
        x1: rect.x1 as f32,
        y1: rect.y1 as f32,
    }
}

fn encode(session: &mut Session, job: &FrameJob<'_>, sequence: u64) -> Result<Vec<u8>, WireError> {
    let mut record = Vec::new();
    let mut writer = FrameWriter::new(
        &mut record,
        (SURFACE, sequence),
        (job.width, job.height),
        job.base_color,
        job.full,
    );
    if job.partial {
        writer.damage_only();
    }
    if !job.full {
        let damage: Vec<WireRect> = job
            .damage
            .iter()
            .copied()
            .filter(|rect| rect.x1 > rect.x0 && rect.y1 > rect.y0)
            .map(wire_rect)
            .collect();
        writer.damage(&damage)?;
        let copies: Vec<ScrollCopy> = job
            .copies
            .iter()
            .map(|copy| ScrollCopy {
                x: copy.x,
                y: copy.y,
                width: copy.width,
                height: copy.height,
                dx: copy.dx,
                dy: copy.dy,
            })
            .collect();
        writer.scroll_copies(&copies)?;
    }
    writer.content(LayerId::ROOT, job.scene.encoding(), session)?;
    for region in &job.backdrop.regions {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a blur radius in pixels; the service checks the range"
        )]
        let backdrop = Backdrop {
            image: session.image(&region.image)?,
            rect: wire_rect(region.rect),
            blur_px: region.blur_px as f32,
            sampling: u8::from(region.sampling == tilo_ui_base::part_paint::Sampling::Blocky),
            cell_px: region.cell_px as f32,
            refraction: {
                let lens = region.refraction;
                [lens.strength, lens.band, lens.radius, lens.dispersion].map(|value| value as f32)
            },
            legible: [
                region.legible.dark,
                region.legible.light,
                region.legible.ground,
            ]
            .map(|value| value as f32),
            ground: region.ground.components,
            stage: region
                .stage
                .as_ref()
                .map(|stage| tilo_render_protocol::frame::BackdropStage {
                    wgsl: stage.wgsl.to_string(),
                    uniforms: stage.uniforms,
                }),
            below: region.below.encoding().clone(),
        };
        writer.backdrop(&backdrop, session)?;
    }
    writer.finish()?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The service end stays open throughout: only stopping ends the wait.
    fn channel() -> (Arc<Channel>, Channel) {
        let (app, service) = Channel::pair().expect("a channel pair");
        (Arc::new(app), service)
    }

    #[test]
    fn a_throttled_frame_is_drawn_again_at_once() {
        assert!(wake_after_drop(&Refusal::Throttled));
        assert!(wake_after_drop(&Refusal::RenderFailed("lost".to_owned())));
        assert!(!wake_after_drop(&Refusal::Invalid("bad".to_owned())));
        assert!(!wake_after_drop(&Refusal::OverLimit("layers".to_owned())));
    }

    tilo_test_env::scenario! {
        fn stopping_closes_the_channel_a_worker_waits_on;

        phase stopping_ends_a_wait_on_a_service_that_never_answers;
        {
            let (app, _service) = channel();
            let sink = Arc::new(Sink::default());
            sink.replace(app.clone());
            let waiting = std::thread::spawn(move || app.recv::<ServiceMessage>());
            sink.stop();
            let received = waiting.join().expect("the waiting thread");
            assert!(matches!(received, Err(ChannelError::Closed)));
            assert!(sink.stopped());
        }

        phase a_channel_opened_after_stopping_is_shut_at_once;
        {
            let sink = Sink::default();
            sink.stop();
            let (app, _service) = channel();
            sink.replace(app.clone());
            assert!(matches!(
                app.recv::<ServiceMessage>(),
                Err(ChannelError::Closed)
            ));
        }
    }
}
