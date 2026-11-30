//! A tilolang package's native part: a program of the package's own, for the work tilolang and
//! the package's wasm leave to native code, and the surface it draws on the GPU itself.
//!
//! A package names the part's crate in its `app` header (`app com.example.shapes "Shapes"
//! (native: "native")`). `tilolang build` compiles it for each target Tilo runs native parts on
//! (Linux) and carries the program in the package. On a device, the part runs the first time one
//! of the package's windows opens there and the person allowed it, as a process of its own in the
//! package's sandbox, with the GPU; it ends with the package's last window there, or when the
//! person takes their answer back.
//!
//! The part holds no state of its own. The package's records stay in tilolang, where the system
//! stores, syncs and versions them: the part follows them over its link ([`Part::follow`]) and
//! draws from them ([`Part::draw`]). What it changes, it changes by running one of the package's
//! own actions ([`Link::act`]), so every change is a typed action of the package, with history,
//! undo and permissions like a press in its window. Its link to the device is the package's: the
//! device admits nothing on it that the package may not do.
//!
//! ```no_run
//! use tilolang_native::{Frame, Link, Part, Record};
//!
//! struct Shapes {
//!     hue: f64,
//! }
//!
//! impl Part for Shapes {
//!     fn follow(&mut self, record: &Record) {
//!         self.hue = record.number("hue").unwrap_or(self.hue);
//!     }
//!
//!     fn draw(&mut self, frame: &mut Frame<'_>) {
//!         frame.clear(tilolang_native::hue(self.hue, frame.seconds));
//!     }
//!
//!     fn press(&mut self, link: &Link, _at: (f64, f64)) {
//!         if let Err(why) = link.act("change_colour", &serde_json::json!({})) {
//!             eprintln!("{why}");
//!         }
//!     }
//! }
//!
//! fn main() -> Result<(), String> {
//!     tilolang_native::run("com.example.shapes", "Shapes", Shapes { hue: 0.0 })
//! }
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

pub use serde_json;
pub use wgpu;

/// How often the part looks at the package's record: often enough that a change made anywhere
/// shows within a frame or two of being seen.
const FOLLOW_EVERY: Duration = Duration::from_millis(150);

/// The part's link to the device: the package's, as the launcher handed it to this process. The
/// device answers Tilo's API (`/v1`) on it as the package, in the workspace the part runs in.
pub struct Link {
    line: Arc<tilo_action_line::LineClient>,
    workspace: String,
    app: String,
}

impl Link {
    /// The link the device handed this process, as the package `app`'s part.
    ///
    /// # Errors
    /// This process was not started as a package's native part, so it has no link.
    pub fn handed(app: &str) -> Result<Self, String> {
        let handed = tilo_action_line::handed::connection().ok_or_else(|| {
            format!(
                "this is the native part of {app}, which runs once the package's window opens on \
                 a Tilo device and the person allowed it: it was started on its own, with no link \
                 to a device"
            )
        })?;
        Ok(Self {
            line: handed.line,
            workspace: handed.workspace,
            app: app.to_owned(),
        })
    }

    /// Run the package's own action `action` with `args`, as a press in its window runs it: its
    /// answer, or why it was refused.
    ///
    /// # Errors
    /// The package has no such action, it refused these arguments, or the person may not run it.
    pub fn act(&self, action: &str, args: &Value) -> Result<Value, String> {
        let target = format!("{}/actions/{action}", self.resource(""));
        self.ask(
            "POST",
            &target,
            &serde_json::to_vec(args).unwrap_or_default(),
        )
    }

    /// The package's record at `path` under it (empty: its root), as it stands now.
    ///
    /// # Errors
    /// There is no such record, or the package may not read it.
    pub fn read(&self, path: &str) -> Result<Record, String> {
        self.ask("GET", &self.resource(path), &[]).map(Record)
    }

    /// The API's address of the package's record at `path` under it.
    fn resource(&self, path: &str) -> String {
        let mut resource = format!("/v1/workspaces/{}/resources/{}", self.workspace, self.app);
        if !path.is_empty() {
            resource.push('/');
            resource.push_str(path);
        }
        resource
    }

    /// Ask the API `method` on `target` with `body`: its answer, or the words of its refusal.
    fn ask(&self, method: &str, target: &str, body: &[u8]) -> Result<Value, String> {
        let headers = vec![("content-type".to_owned(), "application/json".to_owned())];
        let (head, pieces) = self
            .line
            .api_request(method, target, headers, body)
            .map_err(|error| format!("the device did not answer: {error:?}"))?;
        let mut answer = Vec::new();
        loop {
            match pieces.recv() {
                Ok(tilo_action_line::ApiHeard::Piece(piece)) => answer.extend(piece),
                Ok(tilo_action_line::ApiHeard::End) => break,
                Err(_) => return Err("the link to the device ended".to_owned()),
            }
        }
        let answer: Value = if answer.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&answer)
                .map_err(|error| format!("the device's answer did not read: {error}"))?
        };
        if head.status >= 400 {
            return Err(refusal(&answer));
        }
        Ok(answer)
    }
}

/// What a refusal says, in its own words when it has them.
fn refusal(refused: &Value) -> String {
    refused
        .pointer("/error/message")
        .and_then(Value::as_str)
        .map_or_else(|| refused.to_string(), str::to_owned)
}

/// A record of the package, as the part follows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Record(pub Value);

impl Record {
    /// The record's field `name`.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Value> {
        self.0
            .get("fields")
            .and_then(|fields| fields.get(name))
            .or_else(|| self.0.get(name))
    }

    /// The record's field `name` as a number.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.field(name).and_then(Value::as_f64)
    }

    /// The record's field `name` as text.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<&str> {
        self.field(name).and_then(Value::as_str)
    }
}

/// One frame of the part's surface, drawn on the GPU.
pub struct Frame<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    /// The surface's texture this frame draws into.
    pub view: &'a wgpu::TextureView,
    pub format: wgpu::TextureFormat,
    /// The surface's size, in pixels.
    pub size: (u32, u32),
    /// Seconds since the part's surface first showed: what an animation runs on.
    pub seconds: f64,
}

impl Frame<'_> {
    /// Fill the whole surface with `colour`.
    pub fn clear(&mut self, colour: wgpu::Color) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("clear"),
            });
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(colour),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        self.queue.submit([encoder.finish()]);
    }
}

/// The colour of `hue` degrees, its lightness breathing slowly with `seconds`.
#[must_use]
pub fn hue(hue: f64, seconds: f64) -> wgpu::Color {
    let lightness = 0.10_f64.mul_add((seconds * 1.5).sin(), 0.55);
    let (r, g, b) = hsl(hue.rem_euclid(360.0), 0.65, lightness);
    wgpu::Color { r, g, b, a: 1.0 }
}

/// `hue` degrees, `saturation` and `lightness` as linear-light red, green and blue.
fn hsl(hue: f64, saturation: f64, lightness: f64) -> (f64, f64, f64) {
    let chroma = (1.0 - 2.0f64.mul_add(lightness, -1.0).abs()) * saturation;
    let second = chroma * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let floor = lightness - chroma / 2.0;
    let (red, green, blue) = match hue {
        hue if hue < 60.0 => (chroma, second, 0.0),
        hue if hue < 120.0 => (second, chroma, 0.0),
        hue if hue < 180.0 => (0.0, chroma, second),
        hue if hue < 240.0 => (0.0, second, chroma),
        hue if hue < 300.0 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let linear = |channel: f64| {
        let channel = channel + floor;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    (linear(red), linear(green), linear(blue))
}

/// What a package's native part does: follow the package's record, draw its surface, and answer
/// the person's presses on it with the package's actions.
pub trait Part: 'static {
    /// The package's root record, as it stands now: what the part draws from. Called once it is
    /// first read, and again each time it changed, whoever changed it.
    fn follow(&mut self, record: &Record);

    /// Draw one frame. The surface is drawn again for every frame the display shows, so an
    /// animation runs on [`Frame::seconds`].
    fn draw(&mut self, frame: &mut Frame<'_>);

    /// The person pressed the surface at `at`, in pixels from its top left. A change is one of
    /// the package's actions, run on `link`.
    fn press(&mut self, link: &Link, at: (f64, f64)) {
        let _ = (link, at);
    }
}

/// Run `part` as the native part of the package `app`, in a window titled `title`, until the
/// device ends it or the window is closed.
///
/// # Errors
/// This process has no link to a device ([`Link::handed`]), or no window or GPU surface could be
/// made.
pub fn run(app: &str, title: &str, part: impl Part) -> Result<(), String> {
    let link = Arc::new(Link::handed(app)?);
    let event_loop = EventLoop::<Record>::with_user_event()
        .build()
        .map_err(|error| format!("no display for the part's window: {error}"))?;
    follow(Arc::clone(&link), event_loop.create_proxy());
    let mut running = Running {
        title: title.to_owned(),
        link,
        part,
        surface: None,
        failed: None,
        pointer: (0.0, 0.0),
        since: Instant::now(),
    };
    event_loop
        .run_app(&mut running)
        .map_err(|error| format!("the part's window ended: {error}"))?;
    running.failed.map_or(Ok(()), Err)
}

/// Follow the package's root record on a thread of its own, handing each new state to the
/// window's loop.
fn follow(link: Arc<Link>, proxy: EventLoopProxy<Record>) {
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            match link.read("") {
                Ok(record) if last.as_ref() != Some(&record) => {
                    if proxy.send_event(record.clone()).is_err() {
                        return;
                    }
                    last = Some(record);
                }
                Ok(_) => {}
                Err(why) => eprintln!("{}: the record could not be read: {why}", link.app),
            }
            std::thread::sleep(FOLLOW_EVERY);
        }
    });
}

/// The part's window and the GPU surface it draws on.
struct Surface {
    window: Arc<Window>,
    target: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
}

impl Surface {
    fn open(event_loop: &ActiveEventLoop, title: &str) -> Result<Self, String> {
        let window = Arc::new(
            event_loop
                .create_window(Window::default_attributes().with_title(title))
                .map_err(|error| format!("the part's window could not open: {error}"))?,
        );
        let instance = wgpu::Instance::default();
        let target = instance
            .create_surface(Arc::clone(&window))
            .map_err(|error| format!("no GPU surface for the part's window: {error}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&target),
            ..Default::default()
        }))
        .map_err(|error| format!("no GPU draws the part's window: {error}"))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|error| format!("the GPU did not open for the part: {error}"))?;
        let size = window.inner_size();
        let config = target
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("the GPU cannot draw the part's window")?;
        target.configure(&device, &config);
        Ok(Self {
            window,
            target,
            device,
            queue,
            config,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.target.configure(&self.device, &self.config);
    }
}

struct Running<P> {
    title: String,
    link: Arc<Link>,
    part: P,
    surface: Option<Surface>,
    failed: Option<String>,
    pointer: (f64, f64),
    since: Instant,
}

impl<P: Part> Running<P> {
    fn draw(&mut self) {
        let Some(surface) = &mut self.surface else {
            return;
        };
        let (wgpu::CurrentSurfaceTexture::Success(texture)
        | wgpu::CurrentSurfaceTexture::Suboptimal(texture)) = surface.target.get_current_texture()
        else {
            // A surface out of date with its window is configured again, and drawn next frame.
            let (width, height) = (surface.config.width, surface.config.height);
            surface.resize(width, height);
            surface.window.request_redraw();
            return;
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.part.draw(&mut Frame {
            device: &surface.device,
            queue: &surface.queue,
            view: &view,
            format: surface.config.format,
            size: (surface.config.width, surface.config.height),
            seconds: self.since.elapsed().as_secs_f64(),
        });
        surface.window.pre_present_notify();
        texture.present();
        surface.window.request_redraw();
    }
}

impl<P: Part> ApplicationHandler<Record> for Running<P> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.surface.is_some() {
            return;
        }
        match Surface::open(event_loop, &self.title) {
            Ok(surface) => {
                surface.window.request_redraw();
                self.since = Instant::now();
                self.surface = Some(surface);
            }
            Err(why) => {
                self.failed = Some(why);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, record: Record) {
        self.part.follow(&record);
        if let Some(surface) = &self.surface {
            surface.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(surface) = &mut self.surface {
                    surface.resize(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (position.x, position.y);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.part.press(&self.link, self.pointer),
            WindowEvent::RedrawRequested => self.draw(),
            _ => {}
        }
    }
}
