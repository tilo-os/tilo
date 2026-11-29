//! Artwork for the applications notifications come from, and for the icons
//! their tray items name.
//!
//! A notification names its app three ways — the id the session attributed
//! it to, the desktop entry its sender hinted, and an icon name the sender
//! claimed — in that order of trust. Each only ever yields pixels: the
//! order decides whose artwork a banner shows, never what the banner says
//! the app is.
//!
//! An icon is looked up in the person's themes and rasterised at the size
//! the banner paints it, which reads the disk. That happens on a worker,
//! and the loop is woken with the answer, so a banner paints its app's
//! letter for the frame before its artwork is there. The icon an installed
//! package signed is resolved by the app lists' own worker
//! ([`crate::lists::AppLists::icons`]), for the same reason.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};

use desktop_entry::icon_theme::{self, IconFormat, IconLookup, IconSearchPath};
use tilo_lock::MutexRecover as _;
use tilo_ui_base::{icons::AppImage, icons::AppImageSource};

use crate::lists::{AppLists, Lists};

/// The most bytes of an icon file the worker reads: an icon is kilobytes,
/// and a hostile or broken theme must not make it parse megabytes.
const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;
/// Largest decoded edge accepted from a raster icon.
const MAX_DECODED_EDGE: u32 = 1024;
/// Rasterisations kept before the cache is cleared and rebuilt.
const CACHE_LIMIT: usize = 512;

/// Where artwork comes from, in trust order.
enum Layer {
    /// An icon name in the person's themes, or an absolute icon path.
    Named(String),
    /// Pixels the sender handed over, already decoded and bounded, one per size it offered; the one
    /// that fills the paint size is picked.
    Pixels(Vec<ui::peniko::ImageData>),
}

/// The artwork of one notification: the first of its layers that has pixels.
pub(crate) struct Artwork {
    key: String,
    layers: Vec<Layer>,
}

impl AppImageSource for Artwork {
    fn key(&self) -> &str {
        &self.key
    }

    /// Never touches the disk on the frame's thread: an icon that is not rasterised yet is asked
    /// for, and this frame paints without it.
    fn pixels(&self, device_px: u32) -> Option<ui::peniko::ImageData> {
        let device_px = device_px.clamp(1, tilo_ui_base::icons::MAX_DEVICE_PX);
        for layer in &self.layers {
            match layer {
                Layer::Pixels(images) => return pick(images, device_px),
                Layer::Named(name) => match registry().answer(name, device_px) {
                    Some(Some(image)) => return Some(image),
                    // This theme has no such icon: the next layer shows.
                    Some(None) => {}
                    None => {
                        registry().ask(name, device_px);
                        return None;
                    }
                },
            }
        }
        None
    }
}

/// The artwork a window brought of its own: the icon the program set for that window, whether it
/// handed over pixels or named a theme icon. Keyed by the window and the icon's serial, so a
/// program that sets another icon is new artwork and the same one is not painted again.
pub(crate) fn window_art(window: u64, icon: &tilo_compositor::WindowIcon) -> AppImage {
    let layers = match icon.artwork() {
        tilo_compositor::IconArtwork::Named(name) => vec![Layer::Named(name.clone())],
        tilo_compositor::IconArtwork::Pixels(images) => {
            let images = images
                .iter()
                .map(|image| {
                    // `wl_shm` pixels, and an X11 window's, are premultiplied.
                    let pixels: Arc<Vec<u8>> = Arc::clone(&image.pixels);
                    let pixels: Arc<dyn AsRef<[u8]> + Send + Sync> = pixels;
                    ui::raster::rgba8_premultiplied(
                        ui::peniko::Blob::new(pixels),
                        image.width,
                        image.height,
                    )
                })
                .collect();
            vec![Layer::Pixels(images)]
        }
    };
    AppImage::new(Artwork {
        key: format!("window:{window}:{}", icon.serial()),
        layers,
    })
}

impl crate::Session {
    /// Hand the shell each window's icon, which it paints on the window's tab and in the switcher:
    /// the icon the program set for that window, else its app's own as the launcher shows it (the
    /// icon its installed package signed, or the one its desktop entry names). A window of an app
    /// with neither shows its app's glyph. Lets go of the icons of windows that closed.
    pub(crate) fn feed_window_artwork(&mut self) {
        let mut shown = BTreeMap::new();
        for (window, _) in self.compositor.windows() {
            // What the artwork comes from: the window's own icon, else its app's, which is looked
            // up once for each app the window says it is.
            let source = match window.icon.as_ref() {
                Some(icon) => format!("window:{}", icon.serial()),
                None => format!("app:{}", window.app_id.as_deref().unwrap_or_default()),
            };
            if self.window_artwork.get(&window.id) != Some(&source) {
                let image = match window.icon.as_ref() {
                    Some(icon) => Some(window_art(window.id, icon)),
                    None => window
                        .app_id
                        .as_deref()
                        .and_then(tilo_ui_base::icons::app_artwork),
                };
                self.shared.handle.set_window_artwork(window.id, image);
            }
            shown.insert(window.id, source);
        }
        for (gone, _) in std::mem::take(&mut self.window_artwork) {
            if !shown.contains_key(&gone) {
                self.shared.handle.set_window_artwork(gone, None);
            }
        }
        self.window_artwork = shown;
    }
}

/// The app `app_id`'s own artwork, as every surface that lists it draws it
/// ([`tilo_ui_base::icons::app_artwork`]): the icon its installed package signed, else the icon its desktop
/// entry names. `None` for an app with neither, which wears its glyph. Never touches the disk on
/// the frame's thread: both are read from the app lists and the memoised entry scan, and the
/// pixels come from the worker.
fn app_art(app_id: &str) -> Option<AppImage> {
    let name = app_icon_name(app_id)?;
    Some(AppImage::new(Artwork {
        key: format!("app:{name}"),
        layers: vec![Layer::Named(name)],
    }))
}

/// The icon that is the app `app_id`'s own: the one its installed package signed, else the one its
/// desktop entry names. A machine's app is named by its desktop id, bare or as search launches it
/// (`host:<id>`).
fn app_icon_name(app_id: &str) -> Option<String> {
    let id = app_id.trim();
    let id = tilo_desktop_search::providers::host_apps::launched(id).unwrap_or(id);
    if id.is_empty() {
        return None;
    }
    installed_icon(id).or_else(|| entry_icon(id))
}

/// The app `app_id`'s own artwork as PNG bytes, `px` square: what a sandboxed app that lists apps
/// is handed, since it reads no icon theme. Reads the disk the first time an icon is asked for at
/// that size, so it is called off the session's loop (the tool service's thread); the pixels are
/// kept in the same cache the frame's artwork reads.
pub(crate) fn app_png(app_id: &str, px: u32) -> Option<Vec<u8>> {
    let name = app_icon_name(app_id)?;
    let px = px.clamp(1, tilo_ui_base::icons::MAX_DEVICE_PX);
    let image = registry().resolve_now(&name, px)?;
    let rgba = image.data.data();
    let encoded = encode_png(rgba, image.width, image.height)?;
    (encoded.len() <= tilo_ui_base::icons::MAX_PNG_BYTES).then_some(encoded)
}

/// Straight-alpha RGBA pixels as a PNG.
fn encode_png(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .map(image::DynamicImage::ImageRgba8)?
        .write_to(&mut bytes, image::ImageFormat::Png)
        .ok()?;
    Some(bytes.into_inner())
}

/// The pixels that fill `device_px` : the smallest offer at least that big, so artwork is never
/// stretched, else the largest there is.
fn pick(images: &[ui::peniko::ImageData], device_px: u32) -> Option<ui::peniko::ImageData> {
    images
        .iter()
        .filter(|image| image.width >= device_px)
        .min_by_key(|image| image.width)
        .or_else(|| images.iter().max_by_key(|image| image.width))
        .cloned()
}

/// The artwork for a notification from `app_id` , hinting `desktop_entry` and the sender's claimed
/// `app_icon` , with `pixels` the sender handed over; keyed by the notification's id and arrival
/// generation so a replaced image is never mistaken for the old one. `None` when nothing names
/// artwork.
pub(crate) fn notification(
    key: String,
    app_id: Option<&str>,
    desktop_entry: Option<&str>,
    app_icon: Option<&str>,
    pixels: Option<ui::peniko::ImageData>,
    sender_name: Option<&str>,
) -> Option<AppImage> {
    let layers = notification_layers(app_id, desktop_entry, app_icon, pixels, sender_name);
    if layers.is_empty() {
        return None;
    }
    Some(AppImage::new(Artwork { key, layers }))
}

/// The layers [`notification`] draws from, in trust order.
fn notification_layers(
    app_id: Option<&str>,
    desktop_entry: Option<&str>,
    app_icon: Option<&str>,
    pixels: Option<ui::peniko::ImageData>,
    sender_name: Option<&str>,
) -> Vec<Layer> {
    let mut layers = Vec::with_capacity(4);
    let attributed = app_id.map(str::trim).filter(|id| !id.is_empty());
    // The app this is from: the one the launcher proved, else the installed app a tool the launcher
    // proved none for names itself after.
    let proven = attributed.filter(|id| !id.starts_with('/'));
    let named = proven.is_none().then(|| caption_app(sender_name)).flatten();
    if let Some(app) = proven.map(str::to_owned).or_else(|| named.clone()) {
        // The icon the installed package of that app signed, else the theme icon named like its id
        // — what most Wayland applications with no desktop entry of their own install. An app the
        // theme does not draw shows the glyph the launcher gives it.
        let name = installed_icon(&app).unwrap_or(app);
        layers.push(Layer::Named(name));
    }
    // A sender with an app of its own is drawn as that app: what it says it is stands only for a
    // sender no app answers for.
    if named.is_none() {
        if let Some(name) = desktop_entry
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .and_then(entry_icon)
        {
            layers.push(Layer::Named(name));
        }
        layers.extend(pixels.map(|image| Layer::Pixels(vec![image])));
        if let Some(name) = app_icon.map(str::trim).filter(|name| !name.is_empty()) {
            layers.push(Layer::Named(name.to_owned()));
        }
    }
    layers
}

/// The icon a desktop entry names, for the entry id `desktop_id` .
fn entry_icon(desktop_id: &str) -> Option<String> {
    desktop_entry::cache::cached_scan(&crate::app_names::entry_locales())
        .find(desktop_id)
        .and_then(|entry| entry.icon.clone())
}

/// The absolute path of the icon the installed package `app_id` signed, as the app lists' worker
/// last resolved it. Never touches the disk: a package installed since is artwork of its own only
/// once the lists were read again, and until then the theme icon named like the id shows.
fn installed_icon(app_id: &str) -> Option<String> {
    let lists = LISTS.lock_recover().as_ref()?.latest();
    installed_icon_in(&lists, app_id)
}

/// The installed app a sender names itself after, for a sender the launcher proved no app for: a
/// link, a script or a tool posting on an app's behalf.
fn caption_app(sender_name: Option<&str>) -> Option<String> {
    let name = sender_name?;
    let lists = LISTS.lock_recover();
    let app = named_app(&lists.as_ref()?.latest(), name);
    drop(lists);
    app
}

/// The installed app that shows itself as `name` , as the launcher lists it: a Tilo package's id,
/// else a host app's desktop-entry icon, else its desktop id — the launcher's own order of names to
/// draw. `None` when this device installs no app by that name.
fn named_app(lists: &AppLists, name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(app) = lists
        .applications
        .iter()
        .find(|app| app.title.trim().eq_ignore_ascii_case(name))
    {
        return Some(app.id.clone());
    }
    lists
        .host_apps
        .iter()
        .find(|app| app.name.trim().eq_ignore_ascii_case(name))
        .map(|app| entry_icon(&app.desktop_id).unwrap_or_else(|| app.desktop_id.clone()))
}

fn installed_icon_in(lists: &AppLists, app_id: &str) -> Option<String> {
    let icons = &lists.icons;
    let app = if icons.contains_key(app_id) {
        app_id.to_owned()
    } else {
        // A notification can name an app by an id it no longer installs under: the package that
        // took its place signed the artwork.
        tilo_action_policy::earlier::held_current(app_id)
    };
    icons
        .get(&app)
        .and_then(|path| path.to_str().map(str::to_owned))
}

/// The app lists search reads of this device, where a notification's app icon is found: set once at
/// startup, kept current by their own worker.
static LISTS: Mutex<Option<Lists>> = Mutex::new(None);

/// Answer an app's artwork from `lists` . Before this — and in a session given lists fixed up
/// front, which are all the artwork there is — only the icons those lists carry are named.
pub(crate) fn set_lists(lists: Lists) {
    tell_names(lists.latest().as_ref());
    *LISTS.lock_recover() = Some(lists);
}

/// Tell this process's own views what the apps installed here are called. The names ride with the
/// workspace's people, so the session's surfaces name an app-made change by the same feed a
/// window does.
pub(crate) fn tell_names(lists: &AppLists) {
    ui::history_source::set_installed_apps(lists.named.clone());
}

/// The app lists as last read, for the names they carry: the installed packages' own names and the
/// machine's desktop entries.
pub(crate) fn app_lists() -> Option<Arc<AppLists>> {
    LISTS.lock_recover().as_ref().map(Lists::latest)
}

/// The app lists as last read, with the generation of the read that produced them. The two come
/// from one reading, so a caller keys its cache on the generation and shows that reading's lists:
/// an install or a removal is a new generation, never the same value at a reused address.
pub(crate) fn app_lists_snapshot() -> Option<(u64, Arc<AppLists>)> {
    LISTS.lock_recover().as_ref().map(Lists::snapshot)
}

/// Wake the loop once artwork is ready, so what paints it repaints with it, and answer every
/// surface of this process that asks for an app's artwork ([`tilo_ui_base::icons::app_artwork`]).
pub(crate) fn set_wake(wake: Arc<dyn Fn() + Send + Sync>) {
    *registry().wake.lock_recover() = Some(wake);
    tilo_ui_base::icons::set_app_artwork(Arc::new(app_art));
}

/// Wake the loop, as artwork that became ready does: for an answer that arrived off its thread.
pub(crate) fn wake_loop() {
    if let Some(wake) = registry().wake.lock_recover().as_ref() {
        wake();
    }
}

struct Registry {
    /// Each icon's pixels at each size; `None` once a theme was found not to have it.
    answers: Mutex<BTreeMap<(String, u32), Option<ui::peniko::ImageData>>>,
    /// What was already asked for, so one frame does not queue it twice.
    asked: Mutex<BTreeSet<(String, u32)>>,
    /// Where work goes; `None` until the worker is started.
    jobs: Mutex<Option<mpsc::Sender<(String, u32)>>>,
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Registry {
        answers: Mutex::new(BTreeMap::new()),
        asked: Mutex::new(BTreeSet::new()),
        jobs: Mutex::new(None),
        wake: Mutex::new(None),
    })
}

impl Registry {
    /// What `name` at `px` rasterises to; `None` while that is still being found out.
    #[expect(
        clippy::option_option,
        reason = "three answers differ: not found out yet, this theme has no such icon, pixels"
    )]
    fn answer(&self, name: &str, px: u32) -> Option<Option<ui::peniko::ImageData>> {
        self.answers
            .lock_recover()
            .get(&(name.to_owned(), px))
            .cloned()
    }

    /// What `name` at `px` rasterises to, found out on this thread when the worker has not yet:
    /// for a caller that may read the disk.
    fn resolve_now(&self, name: &str, px: u32) -> Option<ui::peniko::ImageData> {
        if let Some(answer) = self.answer(name, px) {
            return answer;
        }
        let answer = resolve(name, px);
        self.remember(name.to_owned(), px, answer.clone());
        answer
    }

    fn remember(&self, name: String, px: u32, answer: Option<ui::peniko::ImageData>) {
        let mut answers = self.answers.lock_recover();
        if answers.len() >= CACHE_LIMIT {
            answers.clear();
        }
        answers.insert((name, px), answer);
    }

    /// Have the worker find out what `name` at `px` is.
    fn ask(&self, name: &str, px: u32) {
        let key = (name.to_owned(), px);
        if !self.asked.lock_recover().insert(key.clone()) {
            return;
        }
        if self.sender().send(key.clone()).is_err() {
            // The worker went away before taking it: let a later frame ask again.
            self.asked.lock_recover().remove(&key);
        }
    }

    /// The queue to the worker, started on first use.
    fn sender(&self) -> mpsc::Sender<(String, u32)> {
        let mut jobs = self.jobs.lock_recover();
        if let Some(jobs) = jobs.as_ref() {
            return jobs.clone();
        }
        let (send, receive) = mpsc::channel::<(String, u32)>();
        let registry = registry();
        if let Err(error) = std::thread::Builder::new()
            .name("tilo-app-icons".to_owned())
            .spawn(move || {
                while let Ok((name, px)) = receive.recv() {
                    let answer = resolve(&name, px);
                    registry.remember(name, px, answer);
                    if let Some(wake) = registry.wake.lock_recover().as_ref() {
                        wake();
                    }
                }
            })
        {
            tracing::warn!(%error, "no worker for application artwork");
        }
        *jobs = Some(send.clone());
        send
    }
}

/// The pixels of an icon an application names for its tray item, looked up in the person's themes —
/// under the item's own `theme_path` first, so an application that ships its theme is drawn from it
/// — and rasterised `device_px` square: `(width, height, straight-alpha RGBA)` , or `None` when no
/// theme has it or it cannot be decoded.
/// This reads the disk, so the tray host calls it while reading an item on its own runtime, never
/// from the session's loop.
pub(crate) fn tray_raster(
    name: &str,
    theme_path: Option<&str>,
    device_px: u32,
) -> Option<(u32, u32, Arc<Vec<u8>>)> {
    let device_px = device_px.clamp(1, tilo_ui_base::icons::MAX_DEVICE_PX);
    let file = match theme_path.map(str::trim).filter(|path| !path.is_empty()) {
        Some(path) => IconLookup::new(
            IconSearchPath::system().with_first_base(PathBuf::from(path)),
            icon_theme::DEFAULT_THEME,
        )
        .find(name, device_px, 1)?,
        None => icon_theme::lookup(name, device_px, 1)?,
    };
    let bytes = read_icon_file(&file.path, MAX_SOURCE_BYTES)?;
    let pixels = match file.format {
        IconFormat::Png => rasterize_png(&bytes, device_px)?,
        IconFormat::Svg => rasterize_svg(&bytes, device_px)?,
    };
    Some((pixels.width, pixels.height, Arc::new(pixels.rgba)))
}

/// The pixels of icon `name` at `px` square, or `None` when no theme has it or it cannot be
/// decoded.
fn resolve(name: &str, px: u32) -> Option<ui::peniko::ImageData> {
    let file = icon_theme::lookup(name, px, 1)?;
    let bytes = read_icon_file(&file.path, MAX_SOURCE_BYTES)?;
    let pixels = match file.format {
        IconFormat::Png => rasterize_png(&bytes, px)?,
        IconFormat::Svg => rasterize_svg(&bytes, px)?,
    };
    Some(ui::raster::rgba8(pixels.rgba, pixels.width, pixels.height))
}

/// The file's bytes, if it is a regular file small enough to be an icon.
fn read_icon_file(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    tilo_files::read_from(file, limit).ok()
}

/// Straight-alpha RGBA pixels, row-major.
struct Pixels {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// `bytes` as a PNG, scaled down to fit `px` square.
fn rasterize_png(bytes: &[u8], px: u32) -> Option<Pixels> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODED_EDGE);
    limits.max_image_height = Some(MAX_DECODED_EDGE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    if decoded.width() == 0 || decoded.height() == 0 {
        return None;
    }
    let decoded = if decoded.width().max(decoded.height()) > px {
        decoded.resize(px, px, image::imageops::FilterType::Triangle)
    } else {
        decoded
    };
    let rgba = decoded.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(Pixels {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

/// `bytes` as an SVG, rendered `px` square with its shape kept.
fn rasterize_svg(bytes: &[u8], px: u32) -> Option<Pixels> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    if !longest.is_finite() || longest <= 0.0 {
        return None;
    }
    let edge = f32::from(u16::try_from(px).ok()?);
    let scale = edge / longest;
    let width = dimension(size.width() * scale)?;
    let height = dimension(size.height() * scale)?;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Some(Pixels {
        width,
        height,
        rgba,
    })
}

/// A rendered edge in whole pixels, at least one.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a finite edge checked to lie in 1..=MAX_DEVICE_PX"
)]
fn dimension(edge: f32) -> Option<u32> {
    let edge = edge.ceil();
    if !edge.is_finite() || edge < 1.0 {
        return Some(1);
    }
    (edge <= f32::from(u16::try_from(tilo_ui_base::icons::MAX_DEVICE_PX).ok()?))
        .then_some(edge as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2×1 PNG: one red pixel beside one blue one.
    fn png() -> Vec<u8> {
        let mut pixels = image::RgbaImage::new(2, 1);
        pixels.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        pixels.put_pixel(1, 0, image::Rgba([0, 0, 255, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(pixels)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("a png encoder");
        bytes.into_inner()
    }
    const SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;

    tilo_test_env::scenario! {
        fn an_icon_is_rasterised_and_picked_at_the_size_asked_for;

        phase an_icons_pixels_are_rasterised_at_the_size_asked_for;
        {
            let png = rasterize_png(&png(), 64).expect("the png decodes");
            assert_eq!((png.width, png.height), (2, 1));
            assert_eq!(png.rgba.get(..4), Some([255, 0, 0, 255].as_slice()));

            let svg = rasterize_svg(SQUARE, 32).expect("the svg rasterises");
            assert_eq!((svg.width, svg.height), (32, 32));
            assert_eq!(svg.rgba.get(..4), Some([255, 0, 0, 255].as_slice()));

            let wide =
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#00ff00"/></svg>"##;
            let kept = rasterize_svg(wide, 20).expect("its shape is kept");
            assert_eq!((kept.width, kept.height), (20, 10));
        }

        phase a_windows_icon_is_shown_at_the_size_that_fills_its_slot;
        // The pixels a window hands over come in several sizes: the one that fills the slot is shown,
        // so the artwork is never stretched.
        {
            let images: Vec<ui::peniko::ImageData> = [16, 32, 48]
                .into_iter()
                .map(|edge| {
                    let bytes = usize::try_from(edge * edge * 4).unwrap_or_default();
                    ui::raster::rgba8_premultiplied(vec![0; bytes], edge, edge)
                })
                .collect();
            let width = |device_px| pick(&images, device_px).map(|image| image.width);
            assert_eq!(width(20), Some(32));
            assert_eq!(width(16), Some(16));
            assert_eq!(width(64), Some(48), "the largest there is, never stretched");
            assert_eq!(pick(&[], 16).map(|image| image.width), None);
        }

        phase a_named_tray_icon_comes_back_as_rgba_pixels;
        // An icon an application names for its tray item is read the way a notification's is:
        // straight-alpha RGBA at the size asked for, and nothing at all for one that cannot be
        // decoded.
        {
            let dir = tempfile::tempdir().expect("a theme");
            let icon = dir.path().join("tray-icon.png");
            std::fs::write(&icon, png()).expect("the icon");
            let name = icon.to_str().expect("a path");
            let (width, height, rgba) = tray_raster(name, None, 16).expect("the icon's pixels");
            assert_eq!((width, height), (2, 1));
            assert_eq!(rgba.get(..4), Some([255, 0, 0, 255].as_slice()));

            let broken = dir.path().join("broken.png");
            std::fs::write(&broken, b"not a png").expect("the file");
            assert_eq!(
                tray_raster(broken.to_str().expect("a path"), None, 16),
                None
            );
            assert_eq!(tray_raster("no-such-icon-anywhere", None, 16), None);
        }
    }

    #[test]
    fn artwork_asks_for_an_icon_once_and_paints_it_when_it_is_there() {
        let dir = tempfile::tempdir().expect("a theme");
        let icon = dir.path().join("so.tilo.mail.png");
        std::fs::write(&icon, png()).expect("the icon");
        // An absolute path names an icon file itself.
        let key = icon.to_str().expect("a path");
        let artwork = notification(
            "notification:1:0".to_owned(),
            None,
            None,
            Some(key),
            None,
            None,
        )
        .expect("named artwork");
        assert_eq!(artwork.key(), "notification:1:0");
        assert!(artwork.pixels(64).is_none(), "not read yet");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while artwork.pixels(64).is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "the worker rasterised it"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let pixels = artwork.pixels(64).expect("its pixels");
        assert_eq!((pixels.width, pixels.height), (2, 1));
    }

    /// An app's own icon is what every surface that lists it paints, asked of the toolkit's one
    /// path, and what a sandboxed app is handed as PNG bytes; both read one cache, so an icon once
    /// rasterised at a size is not read again. An app with no icon is no artwork: its glyph shows.
    #[test]
    fn an_apps_own_icon_is_its_artwork_everywhere_and_is_cached_per_size() {
        let dir = tempfile::tempdir().expect("a package");
        let icon = dir.path().join("mail.svg");
        std::fs::write(&icon, SQUARE).expect("the icon");
        set_lists(Lists::fixed(AppLists {
            icons: [("so.tilo.mail".to_owned(), icon.clone())].into(),
            ..AppLists::default()
        }));
        set_wake(Arc::new(|| {}));

        let image = tilo_ui_base::icons::app_artwork("so.tilo.mail").expect("the app's artwork");
        assert!(image.pixels(32).is_none(), "the frame never reads the disk");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while image.pixels(32).is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "the worker rasterised it"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let pixels = image.pixels(32).expect("its pixels");
        assert_eq!(
            (pixels.width, pixels.height),
            (32, 32),
            "at the size it is painted"
        );

        let png = app_png("so.tilo.mail", 48).expect("handed over as a png");
        let decoded = image::load_from_memory(&png).expect("a png").into_rgba8();
        assert_eq!(decoded.dimensions(), (48, 48));
        assert_eq!(decoded.get_pixel(0, 0).0, [255, 0, 0, 255]);

        // Once rasterised at a size, an icon is not read again.
        std::fs::remove_file(&icon).expect("the icon goes");
        assert!(app_png("so.tilo.mail", 48).is_some(), "kept at that size");
        assert!(
            app_png("so.tilo.mail", 64).is_none(),
            "another size reads the disk"
        );

        assert!(
            tilo_ui_base::icons::app_artwork("so.tilo.none").is_none(),
            "no icon: the glyph"
        );
        assert!(app_png("so.tilo.none", 48).is_none());
        assert!(app_png("host:", 48).is_none());
    }

    #[test]
    fn nothing_that_names_artwork_is_no_artwork() {
        assert!(
            notification("notification:2:0".to_owned(), None, None, None, None, None).is_none()
        );
    }

    /// A program the launcher proved no app for (a tool posting for one) is drawn by the installed
    /// app its caption names: each app by its own name, an app the device does not install by none.
    #[test]
    fn an_installed_app_is_found_by_the_name_a_sender_claimed() {
        let lists = AppLists {
            applications: vec![
                tilo_desktop_search::providers::AppEntry {
                    id: "so.tilo.notes".to_string(),
                    title: "Notes".to_string(),
                    category: None,
                },
                tilo_desktop_search::providers::AppEntry {
                    id: "so.tilo.chat".to_string(),
                    title: "Chat".to_string(),
                    category: None,
                },
            ],
            ..AppLists::default()
        };
        assert_eq!(
            named_app(&lists, " notes ").as_deref(),
            Some("so.tilo.notes"),
            "a claimed name is matched as the launcher lists it"
        );
        assert_eq!(named_app(&lists, "CHAT").as_deref(), Some("so.tilo.chat"));
        assert_ne!(
            named_app(&lists, "Notes"),
            named_app(&lists, "Chat"),
            "each app answers with its own name"
        );
        assert_eq!(
            named_app(&lists, "Krita"),
            None,
            "no installed app of that name answers"
        );
    }

    /// A tool posting on an installed app's behalf is drawn by that app: the icon name it claimed
    /// is no mark for an app. A tool no app answers for still shows its own.
    #[test]
    fn a_claimed_icon_stands_only_for_a_sender_no_app_answers_for() {
        set_lists(Lists::fixed(AppLists {
            applications: vec![tilo_desktop_search::providers::AppEntry {
                id: "so.tilo.notes".to_string(),
                title: "Notes".to_string(),
                category: None,
            }],
            ..AppLists::default()
        }));
        let layers = |sender: Option<&str>| {
            let layers = notification_layers(
                Some("/usr/bin/notify-send"),
                None,
                Some("dialog-information"),
                None,
                sender,
            );
            layers
                .into_iter()
                .map(|layer| match layer {
                    Layer::Named(name) => Some(name),
                    Layer::Pixels(_) => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            layers(Some("Notes")),
            vec![Some("so.tilo.notes".to_string())],
            "the app's own artwork is the mark, not the icon the tool named"
        );
        assert_eq!(
            layers(Some("Krita")),
            vec![Some("dialog-information".to_string())],
            "no app answers for that name: the sender's own icon shows"
        );
        assert_eq!(layers(None), vec![Some("dialog-information".to_string())]);
    }

    #[test]
    fn icon_reads_enforce_the_byte_bound_even_past_metadata() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_icon_file(&dir.path().join("missing"), 16), None);
        assert_eq!(read_icon_file(dir.path(), 16), None);

        let exact = dir.path().join("exact.svg");
        std::fs::write(&exact, [b'a'; 16]).expect("exact");
        assert_eq!(read_icon_file(&exact, 16).as_deref(), Some(&[b'a'; 16][..]));

        let over = dir.path().join("over.svg");
        std::fs::write(&over, [b'a'; 17]).expect("over");
        assert_eq!(read_icon_file(&over, 16), None);

        #[cfg(target_os = "linux")]
        {
            let stat = Path::new("/proc/self/stat");
            assert!(std::fs::metadata(stat).expect("stat").is_file());
            assert_eq!(std::fs::metadata(stat).expect("stat").len(), 0);
            assert_eq!(
                read_icon_file(stat, 16),
                None,
                "a source yielding more bytes than its metadata claimed must be refused"
            );
        }
    }
}
