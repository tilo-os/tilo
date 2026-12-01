//! The GBM calls the service allocates dma-bufs with, from the system's
//! `libgbm` loaded when a render node is first opened.
//!
//! Linking `libgbm` would make every program carrying the render service
//! need it to start at all, the daemon included: a server has no display and
//! no Mesa, and its daemon must start without them. A machine with a render
//! node has the library, and an allocator there loads it once.

use std::ffi::{c_int, c_void};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Arc, OnceLock};

pub const FORMAT_XBGR8888: u32 = u32::from_le_bytes(*b"XB24");
pub const FORMAT_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");
/// `GBM_BO_USE_RENDERING`.
pub const USE_RENDERING: u32 = 1 << 2;
/// `GBM_BO_USE_LINEAR`.
pub const USE_LINEAR: u32 = 1 << 4;
const MODIFIER_LINEAR: u64 = 0;

type CreateDevice = unsafe extern "C" fn(c_int) -> *mut c_void;
type DestroyDevice = unsafe extern "C" fn(*mut c_void);
type CreateWithModifiers2 =
    unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u64, u32, u32) -> *mut c_void;
type Create = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32) -> *mut c_void;
type PlaneFd = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type PlaneValue = unsafe extern "C" fn(*mut c_void, c_int) -> u32;
type DestroyBo = unsafe extern "C" fn(*mut c_void);

struct Calls {
    create_device: CreateDevice,
    destroy_device: DestroyDevice,
    create_with_modifiers2: CreateWithModifiers2,
    create: Create,
    fd_for_plane: PlaneFd,
    offset: PlaneValue,
    stride_for_plane: PlaneValue,
    destroy_bo: DestroyBo,
    /// Kept loaded for as long as the process runs: the calls above point
    /// into it.
    _library: libloading::Library,
}

fn calls() -> io::Result<&'static Calls> {
    static CALLS: OnceLock<Result<Calls, String>> = OnceLock::new();
    CALLS
        .get_or_init(|| load().map_err(|error| format!("libgbm could not be loaded: {error}")))
        .as_ref()
        .map_err(|error| io::Error::other(error.clone()))
}

fn load() -> Result<Calls, libloading::Error> {
    // SAFETY: libgbm's initialisers only set up its own state, and each
    // symbol is read with the signature gbm.h declares for it.
    unsafe {
        let library = libloading::Library::new("libgbm.so.1")?;
        Ok(Calls {
            create_device: *library.get(b"gbm_create_device\0")?,
            destroy_device: *library.get(b"gbm_device_destroy\0")?,
            create_with_modifiers2: *library.get(b"gbm_bo_create_with_modifiers2\0")?,
            create: *library.get(b"gbm_bo_create\0")?,
            fd_for_plane: *library.get(b"gbm_bo_get_fd_for_plane\0")?,
            offset: *library.get(b"gbm_bo_get_offset\0")?,
            stride_for_plane: *library.get(b"gbm_bo_get_stride_for_plane\0")?,
            destroy_bo: *library.get(b"gbm_bo_destroy\0")?,
            _library: library,
        })
    }
}

/// A GBM device on an open render node.
pub struct Device(Arc<Opened>);

/// The device itself, held by every buffer made on it: libgbm destroys a
/// device only after its buffers.
struct Opened {
    raw: *mut c_void,
    calls: &'static Calls,
    /// The node the device allocates on; closed after the device.
    _node: std::fs::File,
}

// SAFETY: libgbm's device and buffer calls are made from one thread at a time
// (the service's), and moving a device or buffer between threads is allowed.
unsafe impl Send for Opened {}
// SAFETY: as above; nothing is called through a shared reference concurrently.
unsafe impl Sync for Opened {}

impl Device {
    /// A device on `node`.
    ///
    /// # Errors
    ///
    /// When libgbm is missing or refuses the node.
    pub fn new(node: std::fs::File) -> io::Result<Self> {
        let calls = calls()?;
        // SAFETY: the descriptor is open and outlives the device (`_node`).
        let raw = unsafe { (calls.create_device)(node.as_raw_fd()) };
        if raw.is_null() {
            return Err(io::Error::other(
                "gbm_create_device refused the render node",
            ));
        }
        Ok(Self(Arc::new(Opened {
            raw,
            calls,
            _node: node,
        })))
    }

    /// A linear buffer of `width` × `height` in `format`: by modifier first,
    /// then by `fallback_flags` alone for a driver that takes no modifier
    /// list.
    ///
    /// # Errors
    ///
    /// When neither allocation succeeds.
    pub fn linear_buffer(
        &self,
        (width, height): (u32, u32),
        format: u32,
        fallback_flags: u32,
    ) -> io::Result<BufferObject> {
        let device = &self.0;
        let modifiers = [MODIFIER_LINEAR];
        // SAFETY: the device is live and the modifier list outlives the call.
        let mut raw = unsafe {
            (device.calls.create_with_modifiers2)(
                device.raw,
                width,
                height,
                format,
                modifiers.as_ptr(),
                1,
                USE_RENDERING,
            )
        };
        if raw.is_null() {
            // SAFETY: as above.
            raw =
                unsafe { (device.calls.create)(device.raw, width, height, format, fallback_flags) };
        }
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(BufferObject {
            raw,
            device: Arc::clone(device),
        })
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: made by gbm_create_device; every buffer made on it held this
        // and is gone.
        unsafe { (self.calls.destroy_device)(self.raw) };
    }
}

/// One GBM buffer.
pub struct BufferObject {
    raw: *mut c_void,
    device: Arc<Opened>,
}

// SAFETY: as for `Opened`.
unsafe impl Send for BufferObject {}

impl BufferObject {
    /// A dma-buf descriptor of plane `plane`.
    ///
    /// # Errors
    ///
    /// When the driver exports none.
    pub fn fd_for_plane(&self, plane: c_int) -> io::Result<OwnedFd> {
        // SAFETY: the buffer is live.
        let fd = unsafe { (self.device.calls.fd_for_plane)(self.raw, plane) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: gbm_bo_get_fd_for_plane returns a new descriptor the caller owns.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    pub fn offset(&self, plane: c_int) -> u32 {
        // SAFETY: the buffer is live.
        unsafe { (self.device.calls.offset)(self.raw, plane) }
    }

    pub fn stride_for_plane(&self, plane: c_int) -> u32 {
        // SAFETY: the buffer is live.
        unsafe { (self.device.calls.stride_for_plane)(self.raw, plane) }
    }
}

impl Drop for BufferObject {
    fn drop(&mut self) {
        // SAFETY: made by the device's create call, dropped once.
        unsafe { (self.device.calls.destroy_bo)(self.raw) };
    }
}
