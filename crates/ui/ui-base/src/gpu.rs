//! wgpu state, asked for in a size this machine can give. This module exists for one line:
//! `RenderContext::new_device` requests the device with [`wgpu::MemoryHints::Manual`] instead of the
//! default.

mod loss;

use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;
use vello::util::RenderSurface;
use wgpu::{
    Adapter, AdapterInfo, Device, DeviceType, Instance, Limits, Queue, Surface,
    SurfaceConfiguration, SurfaceTarget, Texture, TextureFormat, TextureView, util::TextureBlitter,
};

/// An adapter and the device opened on it.
pub struct DeviceHandle {
    pub adapter: Adapter,
    pub device: Device,
    pub queue: Queue,
    loss: DeviceLossMonitor,
    /// Whether a window surface has been reported to use this adapter: a device opened ahead of its
    /// window is reported when one first takes it.
    surface_reported: bool,
    #[cfg(all(windows, feature = "dx12-shader-cache"))]
    shader_cache: Option<crate::dx12_shader_cache::CacheSession>,
}

pub use loss::{
    LossWatch, NOT_PROGRESSING_AFTER, Recovery, SubmittedWork, recover,
    reset_software_fallback_for_test, software_fallback,
};

/// Shared observation of the context-owned device loss callback, and of a loss declared for a GPU that
/// stopped finishing work ([`LossWatch`]).
#[derive(Clone, Default)]
pub struct DeviceLossMonitor(Arc<Mutex<Option<String>>>);

impl DeviceLossMonitor {
    /// Actual device loss reason, when the context callback has observed one.
    pub fn reason(&self) -> Option<String> {
        self.0.lock_recover().clone()
    }
}

impl DeviceHandle {
    /// Save the shaders DirectX 12 compiled since this device opened into the app's private shader
    /// cache, off the drawing thread, so its next start on this computer reuses them; with startup
    /// metrics on, also print the cache's hits and misses. The runner calls it once its
    /// renderer's pipelines are started.
    #[cfg(all(windows, feature = "dx12-shader-cache"))]
    pub fn finish_shader_cache(&self) {
        crate::dx12_shader_cache::report(&self.device);
        if let Some(cache) = &self.shader_cache {
            cache.finish(&self.device);
        }
    }

    /// Observe loss without replacing the context-owned callback.
    pub fn loss_monitor(&self) -> DeviceLossMonitor {
        self.loss.clone()
    }

    /// A method as well as a field, because vello's handle offers one and call
    /// sites were written against it.
    pub fn adapter(&self) -> &Adapter {
        &self.adapter
    }

    /// The same driver's device on a fresh instance of this adapter's backend, with this device's
    /// features and limits.
    pub fn open_peer(&self) -> Option<(Device, Queue)> {
        let info = self.adapter.get_info();
        let backends = wgpu::Backends::from(info.backend);
        let instance = Instance::new(wgpu::InstanceDescriptor {
            display: None,
            backends,
            flags: wgpu::InstanceFlags::from_build_config().with_env(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::from_env_or_default(),
        });
        let adapter = pollster::block_on(instance.enumerate_adapters(backends))
            .into_iter()
            .find(|adapter| {
                let peer = adapter.get_info();
                (peer.name.as_str(), peer.driver.as_str(), peer.device_type)
                    == (info.name.as_str(), info.driver.as_str(), info.device_type)
            })?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: self.device.features(),
            required_limits: self.device.limits(),
            memory_hints: MEMORY_HINTS,
            ..Default::default()
        }))
        .ok()
    }
}

/// See the module header for the default's cost. `MemoryUsage` (8 MB first block, 64 MB
/// largest) is still not enough, because the block size doubles with every block a process opens
/// (`min << active_general_blocks`, capped at the maximum): one idle app held
/// 4+8+16+32+64 = 124 MB of blocks to suballocate ~50 MB of buffers out of.
///
/// Fixed 4 MB blocks stop the doubling. Anything larger gets a dedicated allocation of it
/// exact size instead (`gpu_allocator`'s `requires_personal_block`), so big buffers cost what
/// they are. 4 MB is the floor wgpu clamps to.
const MEMORY_HINTS: wgpu::MemoryHints = wgpu::MemoryHints::Manual {
    suballocated_device_memory_block_size: (4 << 20)..(4 << 20),
};

/// wgpu state for one process, with a memory hint that fits a shared GPU.
pub struct RenderContext {
    pub instance: Instance,
    pub devices: Vec<DeviceHandle>,
    /// Backends to start `instance` again with if its offer no adapter at all, before any device or
    /// surface came from it (`default_backends`).
    fallback: Option<wgpu::Backends>,
    backend_options: wgpu::BackendOptions,
    #[cfg(all(windows, feature = "dx12-shader-cache"))]
    compiler_identity: Option<Arc<crate::dx12_shader_cache::CompilerIdentity>>,
}

impl Default for RenderContext {
    fn default() -> Self {
        Self::new()
    }
}

/// What the surface is rendered into before being blitted to it. vello renders
/// with a compute shader, which cannot bind a surface texture on most backends,
/// so the intermediate is not optional.
fn create_targets(width: u32, height: u32, device: &Device) -> (Texture, TextureView) {
    let target_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("quick-ui-surface-target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        format: TextureFormat::Rgba8Unorm,
        view_formats: &[],
    });
    let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());
    (target_texture, target_view)
}

/// How far past a frame's edge a swapchain that crops its frames reaches when it is made.
const SWAPCHAIN_STEP: u32 = 128;

/// The swapchain a surface that crops its frames draws a frame of `frame` pixels in, having
/// `current`: the same one while the frame fits and fills at least half of it, else one
/// [`SWAPCHAIN_STEP`]-rounded past the frame, so a window growing and shrinking by some rows
/// at a time keeps the swapchain it has.
fn swapchain_size(frame: (u32, u32), current: (u32, u32), limit: u32) -> (u32, u32) {
    let area = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
    if frame.0 <= current.0 && frame.1 <= current.1 && 2 * area(frame) >= area(current) {
        return current;
    }
    let past = |edge: u32| {
        edge.div_ceil(SWAPCHAIN_STEP)
            .saturating_mul(SWAPCHAIN_STEP)
            .min(limit.max(edge))
    };
    (past(frame.0), past(frame.1))
}

/// The largest texture edge of every device this module opens: wgpu's
/// default, which `required_limits` keeps. A window's frame is fitted under
/// it before it is drawn (`crate::scale::fit_to_texture_limit`), since a
/// surface target past it fails validation and the window stops.
#[must_use]
pub fn requested_texture_limit() -> u32 {
    Limits::default().max_texture_dimension_2d
}

/// Whether this process's frames are drawn on the CPU (by its render thread, the render service
/// or the session's compositor): every window it draws then draws as under Reduce transparency,
/// since blurring what lies below floating material there costs seconds a frame.
pub static DRAWS_ON_CPU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a host on this adapter rasterizes its frames on the CPU (`tilo_ui_render::cpu_raster`) and uploads
/// the pixels, instead of running vello's compute pipelines on an emulated GPU: a SwiftShader page
/// draws its first frame this way before any pipeline compiles.
pub fn rasterizes_on_cpu(adapter: &AdapterInfo) -> bool {
    adapter.device_type == DeviceType::Cpu
}

/// wgpu's defaults, except the two a renderer's scratch buffers are bound
/// against, which come from the adapter.
///
/// The default `max_storage_buffer_binding_size` is 128 MiB whatever the
/// hardware can do, and vello binds each bump buffer whole. A 5120x2880
/// output legitimately needs more than that; asking for what the adapter
/// supports (4 GiB on RADV) costs nothing until a buffer is allocated.
fn required_limits(adapter: &Limits) -> Limits {
    Limits {
        max_storage_buffer_binding_size: adapter.max_storage_buffer_binding_size,
        max_buffer_size: adapter.max_buffer_size,
        ..Limits::default()
    }
}

/// The backends a context's instance is made with, and those it is made again with when the first offer
/// no adapter at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BackendChoice {
    pub(crate) primary: wgpu::Backends,
    pub(crate) fallback: Option<wgpu::Backends>,
}

impl BackendChoice {
    const fn only(backends: wgpu::Backends) -> Self {
        Self {
            primary: backends,
            fallback: None,
        }
    }
}

static PREFERRED_ADAPTER: std::sync::OnceLock<fn(&Adapter) -> bool> = std::sync::OnceLock::new();

/// Open the process's devices on the first adapter `accepts`, unless
/// `WGPU_ADAPTER_NAME` names another. A process whose frames another process
/// shows names that one's GPU here, so what it draws is allocated in that
/// GPU's memory. Only devices opened afterwards follow it.
pub fn prefer_adapter(accepts: fn(&Adapter) -> bool) {
    let _ = PREFERRED_ADAPTER.set(accepts);
}

/// Which of a machine's GPUs new devices are asked for, where the process
/// chose ([`prefer_power`]); otherwise `WGPU_POWER_PREF`, or wgpu's default.
static PREFERRED_POWER: Mutex<Option<wgpu::PowerPreference>> = Mutex::new(None);

/// Ask for adapters by `power` from now on: devices opened afterwards come
/// from the GPU it names. A page has no other say in which GPU the browser
/// hands it, and on a laptop with two the right one is the one that drives
/// the display (`LowPower`): a canvas the other draws must cross over to it.
pub fn prefer_power(power: wgpu::PowerPreference) {
    *PREFERRED_POWER.lock_recover() = Some(power);
}

/// The backends a context starts with when `WGPU_BACKEND` names none.
///
/// Windows uses DX12 alone: probing every backend can enter optional Vulkan
/// translation-layer drivers before a working DX12 adapter is selected.
/// Every Android device the app installs on has Vulkan 1.1. A native process
/// elsewhere leaves OpenGL out whenever it could not be chosen anyway
/// (`native::gpu_backends`).
fn default_backends() -> BackendChoice {
    platform_backends(native_backends)
}

/// Windows' and Android's fixed choice ([`default_backends`]), and `native`'s
/// on every other platform.
fn platform_backends(native: fn() -> BackendChoice) -> BackendChoice {
    if cfg!(target_os = "windows") {
        BackendChoice::only(wgpu::Backends::DX12)
    } else if cfg!(target_os = "android") {
        BackendChoice::only(wgpu::Backends::VULKAN)
    } else {
        native()
    }
}

#[cfg(feature = "native")]
fn native_backends() -> BackendChoice {
    crate::native::gpu_backends::default_choice()
}

#[cfg(not(feature = "native"))]
fn native_backends() -> BackendChoice {
    BackendChoice::only(wgpu::Backends::all())
}

/// The backends of the process that drives the display, when `WGPU_BACKEND` names none
/// (`native::gpu_backends::beside_the_display`).
fn display_backends() -> BackendChoice {
    platform_backends(native_display_backends)
}

#[cfg(feature = "native")]
fn native_display_backends() -> BackendChoice {
    crate::native::gpu_backends::beside_the_display()
}

#[cfg(not(feature = "native"))]
fn native_display_backends() -> BackendChoice {
    native_backends()
}

#[cfg(feature = "native")]
fn adapter_named_by_env() -> bool {
    crate::native::gpu_backends::adapter_named()
}

#[cfg(not(feature = "native"))]
fn adapter_named_by_env() -> bool {
    true
}

fn create_instance(backends: wgpu::Backends, backend_options: &wgpu::BackendOptions) -> Instance {
    let instance = Instance::new(wgpu::InstanceDescriptor {
        display: None,
        backends,
        flags: {
            let flags = wgpu::InstanceFlags::from_build_config();
            // The Android emulator's Vulkan driver crashes in
            // vkSetDebugUtilsObjectNameEXT; `WGPU_DEBUG=1` still asks
            // for object labels.
            #[cfg(target_os = "android")]
            let flags = flags.difference(wgpu::InstanceFlags::DEBUG);
            flags.with_env()
        },
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: backend_options.clone(),
    });
    tilo_startup_metrics::mark("gpu-instance-created");
    instance
}

impl RenderContext {
    /// A context on the backends `WGPU_BACKEND` names, or this platform's
    /// `default_backends`. `WGPU_BACKEND` stays available for explicit
    /// diagnostics and alternate drivers, and is never second-guessed.
    pub fn new() -> Self {
        Self::with_backends(
            wgpu::Backends::from_env().map_or_else(default_backends, BackendChoice::only),
        )
    }

    /// A context for the process whose compositor drives the display, made before that compositor
    /// opened the display's device: it initialises no driver that could open the device first.
    pub(crate) fn beside_the_display() -> Self {
        Self::with_backends(
            wgpu::Backends::from_env().map_or_else(display_backends, BackendChoice::only),
        )
    }

    pub(crate) fn with_backends(choice: BackendChoice) -> Self {
        let backend_options = wgpu::BackendOptions::from_env_or_default();
        #[cfg(windows)]
        let backend_options = {
            let mut options = backend_options;
            if wgpu::Dx12Compiler::from_env().is_none()
                && let Some(compiler) = std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(|path| path.join("dxcompiler.dll")))
                    .filter(|path| path.is_file())
            {
                options.dx12.shader_compiler = wgpu::Dx12Compiler::DynamicDxc {
                    dxc_path: compiler.to_string_lossy().into_owned(),
                };
            }
            options
        };
        #[cfg(all(windows, feature = "dx12-shader-cache"))]
        let compiler_identity =
            crate::dx12_shader_cache::CompilerIdentity::open(&backend_options.dx12.shader_compiler);
        #[cfg(all(windows, feature = "dx12-shader-cache"))]
        let backend_options = {
            let mut options = backend_options;
            if let Some(compiler) = &compiler_identity {
                options.dx12.shader_compiler = compiler.compiler();
            }
            options
        };
        Self {
            instance: create_instance(choice.primary, &backend_options),
            devices: Vec::new(),
            fallback: choice.fallback,
            backend_options,
            #[cfg(all(windows, feature = "dx12-shader-cache"))]
            compiler_identity,
        }
    }

    /// Before the first device or surface comes from `instance`: if it may
    /// still be replaced and offers no adapter at all, make it again with the
    /// fallback backends, once. Nothing of the first instance exists yet, so
    /// nothing of it can meet the new one; afterwards the instance stays.
    /// Free once settled.
    async fn settle_backends(&mut self) {
        let Some(fallback) = self.fallback.take() else {
            return;
        };
        if self.devices.is_empty()
            && self
                .instance
                .enumerate_adapters(wgpu::Backends::all())
                .await
                .is_empty()
        {
            tilo_startup_metrics::mark("gpu-instance-fallback");
            self.instance = create_instance(fallback, &self.backend_options);
        }
    }

    /// The adapter for a new device. The first device decides the instance
    /// for good (`settle_backends`).
    ///
    /// Asking wgpu for an adapter enumerates every adapter, and so does
    /// settling. So the first request goes to the primary instance at once,
    /// and the instance is settled (and the request repeated) only when that
    /// finds nothing. With `WGPU_ADAPTER_NAME` set it is settled first
    /// instead: wgpu then panics on an instance that offers no adapter
    /// rather than failing.
    async fn request_adapter(
        &mut self,
        compatible_surface: Option<&Surface<'_>>,
    ) -> Option<wgpu::Adapter> {
        if software_fallback().is_some() {
            self.settle_backends().await;
            return loss::software_adapter(&self.instance).await;
        }
        if let Some(accepts) = PREFERRED_ADAPTER.get().filter(|_| !adapter_named_by_env()) {
            for adapter in self
                .instance
                .enumerate_adapters(wgpu::Backends::VULKAN)
                .await
            {
                if accepts(&adapter) {
                    return Some(adapter);
                }
            }
        }
        let preferred_power = *PREFERRED_POWER.lock_recover();
        if let Some(power_preference) = preferred_power {
            self.settle_backends().await;
            return self
                .instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference,
                    force_fallback_adapter: false,
                    compatible_surface,
                })
                .await
                .ok();
        }
        if self.fallback.is_some()
            && self.devices.is_empty()
            && !adapter_named_by_env()
            && let Ok(adapter) = wgpu::util::initialize_adapter_from_env_or_default(
                &self.instance,
                compatible_surface,
            )
            .await
        {
            self.fallback = None;
            return Some(adapter);
        }
        self.settle_backends().await;
        wgpu::util::initialize_adapter_from_env_or_default(&self.instance, compatible_surface)
            .await
            .ok()
    }

    /// Index of a device that can present to `compatible_surface`, opening one
    /// if none of the existing devices can.
    pub async fn device(&mut self, compatible_surface: Option<&Surface<'_>>) -> Option<usize> {
        let compatible = match compatible_surface {
            Some(s) => self
                .devices
                .iter()
                .enumerate()
                .find(|(_, d)| d.adapter.is_surface_supported(s))
                .map(|(i, _)| i),
            None => (!self.devices.is_empty()).then_some(0),
        };
        if compatible.is_none() {
            return self.new_device(compatible_surface).await;
        }
        compatible
    }

    async fn new_device(&mut self, compatible_surface: Option<&Surface<'_>>) -> Option<usize> {
        tilo_startup_metrics::mark("gpu-adapter-request-start");
        let adapter = self.request_adapter(compatible_surface).await?;
        tilo_startup_metrics::mark("gpu-adapter-request-done");
        if compatible_surface.is_some() {
            tilo_startup_metrics::mark("gpu-adapter-report-start");
            report_adapter(&self.instance, &adapter).await;
            tilo_startup_metrics::mark("gpu-adapter-report-done");
        }
        let features = adapter.features();
        let maybe_features = wgpu::Features::CLEAR_TEXTURE | wgpu::Features::PIPELINE_CACHE;
        let diagnostics = &tilo_process::environment::environment().diagnostics;
        let gpu_timestamps_requested = diagnostics.gpu_timestamps;
        let dispatch_timestamps_requested = diagnostics.gpu_dispatch_timestamps;
        let timestamp_feature = wgpu::Features::TIMESTAMP_QUERY;
        let inside_pass_feature = wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES;
        let timestamp_features = if gpu_timestamps_requested && features.contains(timestamp_feature)
        {
            if dispatch_timestamps_requested && features.contains(inside_pass_feature) {
                timestamp_feature | inside_pass_feature
            } else {
                if dispatch_timestamps_requested {
                    eprintln!(
                        "tilo: VELLO_GPU_DISPATCH_TIMESTAMPS=1 requested, but this adapter does not support TIMESTAMP_QUERY_INSIDE_PASSES"
                    );
                }
                timestamp_feature
            }
        } else {
            if gpu_timestamps_requested {
                eprintln!(
                    "tilo: VELLO_GPU_TIMESTAMPS=1 requested, but this adapter does not support TIMESTAMP_QUERY"
                );
            }
            if dispatch_timestamps_requested {
                eprintln!(
                    "tilo: VELLO_GPU_DISPATCH_TIMESTAMPS=1 requires VELLO_GPU_TIMESTAMPS=1 with TIMESTAMP_QUERY"
                );
            }
            wgpu::Features::empty()
        };
        tilo_startup_metrics::mark("gpu-device-request-start");
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: None,
                required_features: (features & maybe_features) | timestamp_features,
                required_limits: required_limits(&adapter.limits()),
                memory_hints: MEMORY_HINTS,
                ..Default::default()
            })
            .await
            .ok()?;
        tilo_startup_metrics::mark("gpu-device-request-done");
        let loss = DeviceLossMonitor::default();
        let observer = loss.clone();
        device.set_device_lost_callback(move |reason, message| {
            let mut recorded = observer.0.lock_recover();
            if recorded.is_none() {
                *recorded = Some(format!("{reason:?}: {message}"));
            }
        });
        #[cfg(all(windows, feature = "dx12-shader-cache"))]
        let shader_cache =
            crate::dx12_shader_cache::CacheSession::load(&device, self.compiler_identity.clone());
        self.devices.push(DeviceHandle {
            adapter,
            device,
            queue,
            loss,
            surface_reported: compatible_surface.is_some(),
            #[cfg(all(windows, feature = "dx12-shader-cache"))]
            shader_cache,
        });
        Some(self.devices.len().saturating_sub(1))
    }

    async fn surface_device(
        &mut self,
        surface: &Surface<'_>,
    ) -> Option<(usize, wgpu::SurfaceCapabilities)> {
        for (id, handle) in self.devices.iter_mut().enumerate() {
            let capabilities = surface_capabilities(surface, &handle.adapter);
            if !capabilities.formats.is_empty() {
                if !handle.surface_reported {
                    handle.surface_reported = true;
                    report_adapter(&self.instance, &handle.adapter).await;
                }
                return Some((id, capabilities));
            }
        }
        let id = self.new_device(Some(surface)).await?;
        let handle = self.devices.get(id)?;
        Some((id, surface_capabilities(surface, &handle.adapter)))
    }

    /// A surface for `window`, rendered at `width` x `height`.
    ///
    /// # Errors
    /// Returns [`CreateSurfaceError::Surface`] if wgpu cannot create a surface for
    /// `window`, [`CreateSurfaceError::NoCompatibleDevice`] if no adapter can present
    /// to it, or [`CreateSurfaceError::UnsupportedSurfaceFormat`] if the surface
    /// offers neither `Rgba8Unorm` nor `Bgra8Unorm`.
    pub async fn create_surface<'w>(
        &mut self,
        window: impl Into<SurfaceTarget<'w>>,
        width: u32,
        height: u32,
        present_mode: wgpu::PresentMode,
    ) -> Result<RenderSurface<'w>, CreateSurfaceError> {
        let surface = self
            .create_surface_unconfigured(window, width, height, present_mode)
            .await?;
        tilo_startup_metrics::mark("surface-initial-configure-start");
        self.configure_surface(&surface);
        tilo_startup_metrics::mark("surface-initial-configure-done");
        Ok(surface)
    }

    /// Build a surface and render targets without creating its swapchain.
    ///
    /// A caller that adjusts alpha or other configuration must configure the
    /// returned surface before acquiring a frame. Native windows do that once
    /// inside their existing validation error scope.
    ///
    /// # Errors
    /// Returns the same surface, device and format errors as [`Self::create_surface`].
    pub async fn create_surface_unconfigured<'w>(
        &mut self,
        window: impl Into<SurfaceTarget<'w>>,
        width: u32,
        height: u32,
        present_mode: wgpu::PresentMode,
    ) -> Result<RenderSurface<'w>, CreateSurfaceError> {
        self.settle_backends().await;
        tilo_startup_metrics::mark("surface-native-create-start");
        let surface = self
            .instance
            .create_surface(window.into())
            .map_err(CreateSurfaceError::Surface)?;
        tilo_startup_metrics::mark("surface-native-create-done");
        tilo_startup_metrics::mark("surface-device-select-start");
        let (dev_id, capabilities) = self
            .surface_device(&surface)
            .await
            .ok_or(CreateSurfaceError::NoCompatibleDevice)?;
        tilo_startup_metrics::mark("surface-device-select-done");
        let handle = self
            .devices
            .get(dev_id)
            .ok_or(CreateSurfaceError::NoCompatibleDevice)?;
        tilo_startup_metrics::mark("surface-capabilities-start");
        let format = if capabilities.formats.contains(&TextureFormat::Rgba8Unorm) {
            TextureFormat::Rgba8Unorm
        } else if capabilities.formats.contains(&TextureFormat::Bgra8Unorm) {
            TextureFormat::Bgra8Unorm
        } else {
            return Err(CreateSurfaceError::UnsupportedSurfaceFormat);
        };
        let direct_copy = format == TextureFormat::Rgba8Unorm
            && capabilities.usages.contains(wgpu::TextureUsages::COPY_DST);
        tilo_startup_metrics::mark("surface-capabilities-done");
        let start = crate::scale::fit_to_texture_limit(
            (width, height),
            1.0,
            handle.device.limits().max_texture_dimension_2d,
        );
        let (width, height) = (start.width, start.height);

        let config = SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | if direct_copy {
                    wgpu::TextureUsages::COPY_DST
                } else {
                    wgpu::TextureUsages::empty()
                },
            format,
            width,
            height,
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
        };
        tilo_startup_metrics::mark("surface-targets-create-start");
        let (target_texture, target_view) = create_targets(width, height, &handle.device);
        tilo_startup_metrics::mark("surface-targets-create-done");
        // A surface the target reaches by a texture copy never blits: its
        // blit pipeline would be compiled on every window's way to its first
        // frame for nothing.
        tilo_startup_metrics::mark("surface-blitter-create-start");
        let blitter = (!direct_copy).then(|| TextureBlitter::new(&handle.device, format));
        tilo_startup_metrics::mark("surface-blitter-create-done");
        let surface = RenderSurface {
            surface,
            config,
            dev_id,
            format,
            target_texture,
            target_view,
            blitter,
        };
        Ok(surface)
    }

    /// Draw frames of `width` × `height` on `surface`. A surface whose window shows only a
    /// frame's own pixels of a larger buffer (`crops`, `tilo_presentation::crops_frames`) keeps
    /// its swapchain while frames fit in it ([`swapchain_size`]): recreating a swapchain waits
    /// for the device to go idle and allocates its buffers, many times the cost of a frame, so a
    /// panel growing a step each frame would trail its content.
    pub fn resize_surface(
        &self,
        surface: &mut RenderSurface<'_>,
        width: u32,
        height: u32,
        crops: bool,
    ) {
        let Some(handle) = self.devices.get(surface.dev_id) else {
            return;
        };
        // Release the old target before allocating the new one: on WebGPU a
        // dropped texture stays resident until JavaScript collects it.
        surface.target_texture.destroy();
        let (texture, view) = create_targets(width, height, &handle.device);
        surface.target_texture = texture;
        surface.target_view = view;
        let current = (surface.config.width, surface.config.height);
        let wanted = if crops && surface.blitter.is_none() {
            swapchain_size(
                (width, height),
                current,
                handle.device.limits().max_texture_dimension_2d,
            )
        } else {
            (width, height)
        };
        if wanted != current {
            (surface.config.width, surface.config.height) = wanted;
            self.configure_surface(surface);
        }
    }

    pub fn configure_surface(&self, surface: &RenderSurface<'_>) {
        let Some(handle) = self.devices.get(surface.dev_id) else {
            return;
        };
        surface.surface.configure(&handle.device, &surface.config);
    }
}

/// Put `surface`'s render target into the acquired `texture` of its swapchain: a texture copy when the
/// surface was configured for one, else its blit.
pub fn draw_target_to_surface(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    surface: &RenderSurface<'_>,
    texture: &Texture,
) {
    match surface.blitter.as_ref() {
        Some(blitter) => blitter.copy(
            device,
            encoder,
            &surface.target_view,
            &texture.create_view(&wgpu::TextureViewDescriptor::default()),
        ),
        None => encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &surface.target_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: surface.target_texture.width(),
                height: surface.target_texture.height(),
                depth_or_array_layers: 1,
            },
        ),
    }
}

/// [`draw_target_to_surface`], submitted on its.
pub fn submit_target_to_surface(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    surface: &RenderSurface<'_>,
    texture: &Texture,
) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    draw_target_to_surface(device, &mut encoder, surface, texture);
    queue.submit([encoder.finish()]);
}

/// Prefix of every line a window prints about the adapter it renders on.
pub const ADAPTER_LINE_PREFIX: &str = "tilo-gpu:";

/// What follows [`ADAPTER_LINE_PREFIX`] when a window presents through a CPU adapter on a machine that
/// has a GPU.
pub const SOFTWARE_FALLBACK_MESSAGE: &str =
    "window renders on a CPU adapter although a GPU is present";

/// The one line naming a window's adapter, e.g.
/// `tilo-gpu: window adapter "Turnip Adreno (TM) X1-85" type=IntegratedGpu backend=Vulkan driver="turnip Mesa driver"`.
fn adapter_line(info: &wgpu::AdapterInfo) -> String {
    format!(
        "{ADAPTER_LINE_PREFIX} window adapter {:?} type={:?} backend={:?} driver={:?}",
        info.name, info.device_type, info.backend, info.driver
    )
}

fn surface_capabilities(surface: &Surface<'_>, adapter: &Adapter) -> wgpu::SurfaceCapabilities {
    tilo_startup_metrics::mark("gpu-surface-capabilities-start");
    let capabilities = surface.get_capabilities(adapter);
    tilo_startup_metrics::mark("gpu-surface-capabilities-done");
    capabilities
}

fn passed_over_hardware(
    chosen: wgpu::DeviceType,
    available: impl IntoIterator<Item = (wgpu::DeviceType, String)>,
) -> Vec<String> {
    if chosen != wgpu::DeviceType::Cpu {
        return Vec::new();
    }
    available
        .into_iter()
        .filter(|(kind, _)| {
            matches!(
                kind,
                wgpu::DeviceType::IntegratedGpu
                    | wgpu::DeviceType::DiscreteGpu
                    | wgpu::DeviceType::VirtualGpu
                    | wgpu::DeviceType::Other
            )
        })
        .map(|(_, name)| name)
        .collect()
}

async fn report_adapter(instance: &Instance, chosen: &Adapter) {
    let info = chosen.get_info();
    crate::diag!("{}", adapter_line(&info));
    if info.device_type != wgpu::DeviceType::Cpu {
        return;
    }
    let available = instance
        .enumerate_adapters(wgpu::Backends::all())
        .await
        .into_iter()
        .map(|adapter| {
            let other = adapter.get_info();
            (
                other.device_type,
                format!("{} ({:?})", other.name, other.backend),
            )
        });
    let hardware = passed_over_hardware(info.device_type, available);
    if hardware.is_empty() {
        return;
    }
    crate::diag!(
        "{ADAPTER_LINE_PREFIX} {SOFTWARE_FALLBACK_MESSAGE}: {:?} chosen over {} \
         because none of them can present to this window (does the compositor \
         advertise zwp_linux_dmabuf_v1 on their render node?)",
        info.name,
        hardware.join(", ")
    );
}

/// Why a surface could not be made.
#[derive(Debug, thiserror::Error)]
pub enum CreateSurfaceError {
    #[error("could not create a wgpu surface for this window: {0}")]
    Surface(#[source] wgpu::CreateSurfaceError),
    #[error("no GPU adapter can present to this surface")]
    NoCompatibleDevice,
    #[error("this surface offers no format vello can render")]
    UnsupportedSurfaceFormat,
}

#[cfg(test)]
mod tests {
    use super::{
        BackendChoice, RenderContext, create_targets, passed_over_hardware, swapchain_size,
    };
    use wgpu::Backends;

    /// A panel that grows and shrinks a few rows a frame, as Quick settings does when a section
    /// opens and closes, makes a swapchain only when it grows past the one it has, never per
    /// frame: making one waits for the device to go idle.
    #[test]
    fn a_panel_growing_a_step_a_frame_keeps_its_swapchain() {
        let limit = 8192;
        let mut current = (380, 344);
        let mut made = Vec::new();
        let open_and_close = (344..=436).chain((344..436).rev());
        for height in open_and_close.clone().chain(open_and_close) {
            let next = swapchain_size((380, height), current, limit);
            assert!(
                next.0 >= 380 && next.1 >= height,
                "the frame fits its swapchain"
            );
            if next != current {
                made.push(next);
                current = next;
            }
        }
        assert_eq!(
            made,
            [(384, 384), (384, 512)],
            "made growing past it, then kept"
        );
        assert_eq!(
            swapchain_size((380, 300), (1280, 800), limit),
            (384, 384),
            "a frame filling less than half of its swapchain gets a smaller one"
        );
        assert_eq!(swapchain_size((8150, 100), (100, 100), limit), (8192, 128));
    }

    #[test]
    fn a_context_whose_backends_offer_no_adapter_starts_again_on_its_fallback_once() {
        let mut context = RenderContext::with_backends(BackendChoice {
            primary: Backends::empty(),
            fallback: Some(Backends::all()),
        });
        let index = pollster::block_on(context.device(None))
            .expect("the fallback instance opens this machine's adapter");
        assert_eq!(index, 0);
        assert!(
            context.fallback.is_none(),
            "an instance is only ever made again once"
        );

        let mut kept = RenderContext::with_backends(BackendChoice {
            primary: Backends::all(),
            fallback: Some(Backends::empty()),
        });
        assert!(
            pollster::block_on(kept.device(None)).is_some(),
            "an instance with an adapter is never replaced"
        );
        assert!(kept.fallback.is_none());
    }
    use crate::offscreen::shared_gpu;
    use wgpu::DeviceType;

    #[test]
    fn a_cpu_adapter_beside_a_gpu_is_reported_as_a_fallback() {
        let adapters = || {
            [
                (DeviceType::IntegratedGpu, "Turnip Adreno X1-85".to_owned()),
                (DeviceType::Cpu, "llvmpipe".to_owned()),
            ]
        };
        assert_eq!(
            passed_over_hardware(DeviceType::Cpu, adapters()),
            ["Turnip Adreno X1-85"]
        );
        assert!(passed_over_hardware(DeviceType::IntegratedGpu, adapters()).is_empty());
        assert!(
            passed_over_hardware(DeviceType::Cpu, [(DeviceType::Cpu, "llvmpipe".to_owned())])
                .is_empty(),
            "a machine with only a software adapter has nothing to fall back from"
        );
    }

    /// The reported kiosk window, 4864x1840 logical at scale 2 over a panel
    /// and a monitor: its surface target failed validation ("Dimension X
    /// value 9728 exceeds the limit of 8192") and the login screen exited.
    /// Fitted to the device limit, the same window gets its target.
    #[test]
    fn a_window_wider_than_any_texture_gets_a_surface_target_at_its_fitted_extent() {
        let mut context = super::RenderContext::new();
        let index = pollster::block_on(context.device(None)).expect("real GPU adapter");
        let device = &context.devices[index].device;
        let limit = device.limits().max_texture_dimension_2d;
        assert_eq!(
            limit,
            super::requested_texture_limit(),
            "windows fit their frames to the limit every device is opened with"
        );
        let window = (limit + limit / 4, 3680);

        // Unfitted, the target is refused: the check observes the failure.
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (refused, _) = create_targets(window.0, window.1, device);
        assert!(
            pollster::block_on(scope.pop()).is_some(),
            "a {}-wide target must exceed the device limit {limit}",
            window.0
        );
        refused.destroy();

        let extent = crate::scale::fit_to_texture_limit(window, 2.0, limit);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (target, _) = create_targets(extent.width, extent.height, device);
        let error = pollster::block_on(scope.pop());
        target.destroy();
        assert!(
            error.is_none(),
            "fitted target {extent:?} refused: {error:?}"
        );
    }

    #[test]
    fn gpu_context_shares_device_loss_callbacks_and_accepts_native_damage() {
        {
            let mut context = super::RenderContext::new();
            let index = pollster::block_on(context.device(None)).expect("real GPU adapter");
            let handle = &context.devices[index];
            let first = handle.loss_monitor();
            let second = handle.loss_monitor();
            assert!(first.reason().is_none());
            handle.device.destroy();
            let _ = handle.device.poll(wgpu::PollType::Poll);
            assert!(
                first.reason().is_some(),
                "context must record actual destroyed-device loss"
            );
            assert_eq!(first.reason(), second.reason());
        }

        {
            let gpu = shared_gpu().expect("shared GPU context for live-target copy test");
            let (target, _) = create_targets(4, 4, &gpu.device);
            assert!(target.usage().contains(wgpu::TextureUsages::COPY_DST));
            let source = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("gpu-test-copy-source"),
                size: wgpu::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("gpu-test-copy-into-live-target"),
                });
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &source,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &target,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
            );
            gpu.queue.submit([encoder.finish()]);
            assert!(
                pollster::block_on(scope.pop()).is_none(),
                "live target rejected COPY_DST damage copy"
            );
        }
    }
}
