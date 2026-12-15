//! Parts of a frame the host composites itself. A part that only fades, grows or moves while it shows
//! the same thing (the overview's ground coming up, its panel rising into place) costs a whole raster
//! of everything it covers on every frame when its pose is drawn into the frame. Everywhere else
//! ([`lifted`] outside a recording) the part is drawn into the frame in its pose, as it always was: the
//! widget draws it one way.
//!
//! A part over the windows ([`over_windows`]) leaves the frame wherever it is drawn, a scene the
//! frame composes later included: a subtree's cache, or the widgets of a frame that draws only its
//! damage ([`nest_scene`], [`append_nested`]). It reaches the frame where that scene lands.

use std::cell::{Cell, RefCell};

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, Vec2};
use vello::peniko::{BlendMode, Fill};

use tilo_ui_base::{scene_parts::PartKey, scene_parts::SectionParts};

/// How a lifted part is drawn this frame instead of at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Its opacity, 0 (invisible) to 1.
    pub opacity: f32,
    /// Scaled by this much about [`Self::pivot`] (1: as it is).
    pub scale: f64,
    /// The point it grows from, in the coordinates it is drawn in.
    pub pivot: Point,
    /// How far it is drawn from where it rests.
    pub offset: Vec2,
}

impl Pose {
    /// At rest: drawn as it stands.
    pub const REST: Self = Self {
        opacity: 1.0,
        scale: 1.0,
        pivot: Point::ORIGIN,
        offset: Vec2::ZERO,
    };

    /// At rest, at `opacity`.
    #[must_use]
    pub const fn faded(opacity: f32) -> Self {
        Self {
            opacity,
            ..Self::REST
        }
    }

    /// What the pose does to what is drawn at rest.
    #[must_use]
    pub fn transform(&self) -> Affine {
        Affine::translate(self.pivot.to_vec2() + self.offset)
            * Affine::scale(self.scale)
            * Affine::translate(-self.pivot.to_vec2())
    }

    fn mapped(self, transform: Affine) -> Self {
        let pivot = transform * self.pivot;
        Self {
            pivot,
            offset: transform * (self.pivot + self.offset) - pivot,
            ..self
        }
    }
}

/// One part a host composites: its scene drawn at rest in the frame's coordinates, the rectangle it may
/// paint and the pose to draw it in.
pub struct Lifted {
    /// Names the part across frames.
    pub key: PartKey,
    /// What it may paint, in the frame's coordinates: nothing outside shows.
    pub bounds: Rect,
    /// Its pose, in the frame's coordinates.
    pub pose: Pose,
    /// What it draws, at rest.
    pub scene: Box<Scene>,
    /// Its damage parts, when the frame's were recorded ([`crate::scene_parts`]).
    pub parts: Option<SectionParts>,
    /// It stands over the windows ([`over_windows`]): a host whose frame is drawn under them
    /// composites this part above them instead.
    pub over_windows: bool,
    /// A banner's visible body in frame pixels, without its shadow. Readouts and pointers
    /// leave input to the window under them.
    pub pointer: Option<Rect>,
}

struct Active {
    root: usize,
    lifted: Vec<Lifted>,
    /// The scenes drawn now and composed into the frame later ([`nest_scene`]).
    nested: Vec<usize>,
    /// The parts over the windows drawn into a nested scene, in its coordinates, waiting for it
    /// to be composed.
    pending: Vec<(usize, Lifted)>,
}

thread_local! {
    static RECORDING: RefCell<Option<Active>> = const { RefCell::new(None) };
    static BANNER_SLOT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Lifts parts out of the frame drawn into `root` until finished. The scene must stay at its address
/// until then.
pub struct Recording {
    previous: Option<Active>,
    finished: bool,
}

impl Recording {
    /// Lift parts out of the frame drawn into `root`.
    #[must_use]
    pub fn begin(root: &Scene) -> Self {
        let active = Active {
            root: std::ptr::from_ref(root) as usize,
            lifted: Vec::new(),
            nested: Vec::new(),
            pending: Vec::new(),
        };
        Self {
            previous: RECORDING.with(|slot| slot.replace(Some(active))),
            finished: false,
        }
    }

    /// The parts lifted out of the frame, bottom first.
    #[must_use]
    pub fn finish(mut self) -> Vec<Lifted> {
        self.finished = true;
        RECORDING
            .with(|slot| slot.replace(self.previous.take()))
            .map(|active| active.lifted)
            .unwrap_or_default()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if !self.finished {
            RECORDING.with(|slot| slot.replace(self.previous.take()));
        }
    }
}

/// Draw a part that may move as a whole: `draw` paints it at rest with the transform it is handed,
/// inside `bounds` (in the coordinates `transform` maps from), and `pose` says how it is drawn this
/// frame.
pub fn lifted(
    scene: &mut Scene,
    transform: Affine,
    (key, bounds): (PartKey, Rect),
    pose: Pose,
    draw: impl FnOnce(&mut Scene, Affine),
) {
    let address = std::ptr::from_ref(scene) as usize;
    let lifts = RECORDING.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|active| active.root == address)
    }) && scene.encoding().draw_tags.is_empty();
    if lifts {
        let mut layer = Box::new(Scene::new());
        if crate::scene_parts::is_tracked(scene) {
            crate::scene_parts::track(&layer);
        }
        draw(&mut layer, transform);
        let lifted = Lifted {
            key,
            bounds: transform.transform_rect_bbox(bounds),
            pose: pose.mapped(transform),
            scene: layer,
            parts: None,
            over_windows: false,
            pointer: None,
        };
        RECORDING.with(|slot| {
            if let Some(active) = slot.borrow_mut().as_mut() {
                active.lifted.push(lifted);
            }
        });
        return;
    }
    drawn_in_pose(scene, transform, bounds, pose, draw);
}

/// Draw a part in `scene` in `pose`, as a frame that keeps it draws it: faded by its opacity,
/// inside `bounds` (in the coordinates `transform` maps from).
fn drawn_in_pose(
    scene: &mut Scene,
    transform: Affine,
    bounds: Rect,
    pose: Pose,
    draw: impl FnOnce(&mut Scene, Affine),
) {
    if pose.opacity <= 0.0 {
        return;
    }
    let placed = transform * pose.transform();
    if pose.opacity >= 1.0 {
        draw(scene, placed);
        return;
    }
    scene.push_layer(
        Fill::NonZero,
        BlendMode::default(),
        pose.opacity,
        transform,
        &bounds,
    );
    draw(scene, placed);
    scene.pop_layer();
}

/// What the layers open in `scene` now do to what is drawn into it: the box they let through, in
/// the scene's coordinates (`None` while none clips), and the opacity they fade it to.
fn enclosing(scene: &Scene) -> (Option<Rect>, f32) {
    scene
        .open_layers()
        .iter()
        .fold((None, 1.0), |(clip, alpha), layer| {
            let clip = Some(clip.map_or(layer.clip, |clip: Rect| clip.intersect(layer.clip)));
            (clip, alpha * layer.alpha)
        })
}

/// `part`, drawn where `scene` stands now, cut to the layers open in it and faded by them: a part
/// that leaves the scene is shown as the scene would have shown it.
fn enclosed_by(scene: &Scene, mut part: Lifted) -> Lifted {
    let (clip, alpha) = enclosing(scene);
    if let Some(clip) = clip {
        part.bounds = part.bounds.intersect(clip);
        part.pointer = part.pointer.map(|rect| rect.intersect(clip));
    }
    part.pose.opacity *= alpha;
    part
}

/// Draw a part that stands over the windows wherever the frame stands (other people's pointers
/// over the window each is on, the readout a key raises): `draw` paints it at rest with the
/// transform it is handed, inside `bounds` (in the coordinates `transform` maps from), and `pose`
/// says how it is drawn this frame. A host whose frame is drawn under the windows (a shell's)
/// composites the part above them, whatever scene of the frame it was drawn into, cut to the clips
/// and faded by the layers open around it there, as the frame would have drawn it; everywhere else
/// it is drawn into the frame where it stands, over what was drawn before it. Returns whether the
/// part left the frame: the frame then holds none of it, and its moving damages nothing there.
pub fn over_windows(
    scene: &mut Scene,
    transform: Affine,
    (key, bounds): (PartKey, Rect),
    pose: Pose,
    draw: impl FnOnce(&mut Scene, Affine),
) -> bool {
    above(scene, transform, (key, bounds), pose, None, draw)
}

/// A shell drawn behind native windows lifts its banners and open menus. When the whole
/// shell covers the windows (a sheet or a question), normal paint order takes precedence.
pub fn with_banners_over_windows<T>(draw: impl FnOnce() -> T) -> T {
    struct Scope(Option<usize>);
    impl Drop for Scope {
        fn drop(&mut self) {
            BANNER_SLOT.set(self.0);
        }
    }
    let _scope = Scope(BANNER_SLOT.replace(Some(0)));
    draw()
}

/// A menu in the desktop's top layer must stand above the client in its window well.
/// Keep the desktop itself underneath. Submenus, scrims and shadows can extend beyond
/// the panel's input bounds, so this pass uses the same viewport as the overlay.
pub fn overlay(
    scene: &mut Scene,
    transform: Affine,
    viewport: Rect,
    modal: bool,
    draw: impl FnOnce(&mut Scene, Affine),
) {
    if modal && BANNER_SLOT.get().is_some() {
        let key = PartKey::new("ui.shell.overlay", ());
        over_windows(scene, transform, (key, viewport), Pose::REST, draw);
    } else {
        draw(scene, transform);
    }
}

/// Draw a banner, lifting its ink and its interactive body together on a shell that needs it.
/// The host keeps one reusable layer per visible slot, independent of the lifetime of a notice.
pub fn banner(
    scene: &mut Scene,
    transform: Affine,
    bounds: Rect,
    pointer: Option<Rect>,
    draw: impl FnOnce(&mut Scene, Affine),
) {
    let Some(slot) = BANNER_SLOT.get() else {
        draw(scene, transform);
        return;
    };
    BANNER_SLOT.set(Some(slot.saturating_add(1)));
    let key = PartKey::new("ui.banner", slot);
    above(scene, transform, (key, bounds), Pose::REST, pointer, draw);
}

fn above(
    scene: &mut Scene,
    transform: Affine,
    (key, bounds): (PartKey, Rect),
    pose: Pose,
    pointer: Option<Rect>,
    draw: impl FnOnce(&mut Scene, Affine),
) -> bool {
    let address = std::ptr::from_ref(scene) as usize;
    let taken = RECORDING.with(|slot| {
        slot.borrow().as_ref().and_then(|active| {
            if active.root == address {
                Some(None)
            } else if active.nested.contains(&address) {
                Some(Some(address))
            } else {
                None
            }
        })
    });
    let Some(nested) = taken else {
        drawn_in_pose(scene, transform, bounds, pose, draw);
        return false;
    };
    let mut layer = Box::new(Scene::new());
    if crate::scene_parts::is_tracked(scene) {
        crate::scene_parts::track(&layer);
    }
    draw(&mut layer, transform);
    let lifted = enclosed_by(
        scene,
        Lifted {
            key,
            bounds: transform.transform_rect_bbox(bounds),
            pose: pose.mapped(transform),
            scene: layer,
            parts: None,
            over_windows: true,
            pointer: pointer.map(|rect| transform.transform_rect_bbox(rect)),
        },
    );
    RECORDING.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            match nested {
                None => active.lifted.push(lifted),
                Some(nested) => active.pending.push((nested, lifted)),
            }
        }
    });
    true
}

/// `child` is a scene drawn now and composed into the frame afterwards with [`append_nested`] (a
/// subtree's cache, a culled frame's widgets): a part over the windows drawn into it waits there,
/// and leaves the frame where `child` lands. `child` must not move until then. A no-op outside a
/// recording.
pub fn nest_scene(child: &Scene) {
    let address = std::ptr::from_ref(child) as usize;
    RECORDING.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut()
            && !active.nested.contains(&address)
        {
            active.nested.push(address);
        }
    });
}

/// Forget the parts over the windows drawn into `child` since [`nest_scene`]: it is about to be
/// drawn again. A tracked part scene leaves tracking before it is dropped, so a scene made later
/// at its address does not take its log.
pub fn forget_nested(child: &Scene) {
    let address = std::ptr::from_ref(child) as usize;
    let forgotten = RECORDING.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(active) = slot.as_mut() else {
            return Vec::new();
        };
        let (forgotten, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut active.pending)
            .into_iter()
            .partition(|(known, _)| *known == address);
        active.pending = kept;
        forgotten
    });
    for (_, part) in forgotten {
        crate::scene_parts::untrack(&part.scene);
    }
}

/// `child` was appended to `scene` with `transform`: the parts over the windows drawn into it
/// since [`nest_scene`] stand where it landed, cut to the clips and faded by the layers open in
/// `scene` there, lifted out of the frame when `scene` is the frame or waiting in `scene` when that
/// is nested in turn, and drawn over `scene` otherwise. Returns how many parts `child` carried. A
/// cache that carried any must be drawn again on every recorded frame: reused, it lifts none of
/// them.
pub fn append_nested(scene: &mut Scene, child: &Scene, transform: Affine) -> usize {
    let child_address = std::ptr::from_ref(child) as usize;
    let parent = std::ptr::from_ref(&*scene) as usize;
    let (carried, root, parent_nested) = RECORDING.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(active) = slot.as_mut() else {
            return (Vec::new(), false, false);
        };
        active.nested.retain(|&known| known != child_address);
        let (carried, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut active.pending)
            .into_iter()
            .partition(|(address, _)| *address == child_address);
        active.pending = kept;
        (
            carried,
            active.root == parent,
            active.nested.contains(&parent),
        )
    });
    let count = carried.len();
    for (_, part) in carried {
        let mut moved = Box::new(Scene::new());
        // The recording names a tracked scene by its address, and the part's scene is dropped
        // here while it records: it leaves the recording first, so a scene made later at that
        // address does not take its log for its own. The scene it moves into is tracked only
        // when it is kept, lifted or waiting in a nested scene, never when it is drawn and
        // dropped here.
        let tracked = crate::scene_parts::is_tracked(&part.scene);
        if tracked {
            crate::scene_parts::untrack(&part.scene);
        }
        let kept = root || parent_nested;
        if tracked && kept {
            crate::scene_parts::track(&moved);
        }
        moved.append(&part.scene, Some(transform));
        let part = Lifted {
            bounds: transform.transform_rect_bbox(part.bounds),
            pose: part.pose.mapped(transform),
            pointer: part.pointer.map(|rect| transform.transform_rect_bbox(rect)),
            scene: moved,
            ..part
        };
        if kept {
            let part = enclosed_by(scene, part);
            RECORDING.with(|slot| {
                if let Some(active) = slot.borrow_mut().as_mut() {
                    if root {
                        active.lifted.push(part);
                    } else {
                        active.pending.push((parent, part));
                    }
                }
            });
        } else if part.pose.opacity > 0.0 {
            // No recording composes `scene`: the part is drawn over it in its pose, cut to the
            // clips it was drawn inside, the layers open in `scene` doing the rest.
            scene.push_layer(
                Fill::NonZero,
                BlendMode::default(),
                part.pose.opacity,
                Affine::IDENTITY,
                &part.bounds,
            );
            scene.append(&part.scene, Some(part.pose.transform()));
            scene.pop_layer();
        }
    }
    count
}

#[cfg(test)]
mod tests {

    use super::*;
    use vello::peniko::Color;

    const KEY: &str = "lift-test";

    fn square(scene: &mut Scene, transform: Affine) {
        scene.fill(
            Fill::NonZero,
            transform,
            Color::WHITE,
            None,
            &Rect::new(0.0, 0.0, 10.0, 10.0),
        );
    }

    tilo_test_env::scenario! {
        fn a_part_is_lifted_out_of_the_frame_only_when_a_recording_can_take_it;

        phase a_part_drawn_first_is_lifted_at_rest_with_its_pose;
        {
            let mut scene = Scene::new();
            let recording = Recording::begin(&scene);
            let pose = Pose {
                opacity: 0.5,
                scale: 0.9,
                pivot: Point::new(5.0, 5.0),
                offset: Vec2::new(0.0, 4.0),
            };
            lifted(
                &mut scene,
                Affine::translate((100.0, 0.0)),
                (PartKey::new(KEY, 0), Rect::new(0.0, 0.0, 10.0, 10.0)),
                pose,
                square,
            );
            let lifted = recording.finish();
            assert!(
                scene.encoding().draw_tags.is_empty(),
                "the frame keeps none of it"
            );
            assert_eq!(lifted.len(), 1);
            let part = &lifted[0];
            assert_eq!(part.bounds, Rect::new(100.0, 0.0, 110.0, 10.0));
            assert_eq!(
                part.pose.pivot,
                Point::new(105.0, 5.0),
                "in the frame's coordinates"
            );
            assert_eq!(part.pose.offset, Vec2::new(0.0, 4.0));
            assert!(!part.scene.encoding().draw_tags.is_empty(), "drawn at rest");
        }

        phase a_part_over_something_drawn_stays_in_the_frame;
        {
            let mut scene = Scene::new();
            let recording = Recording::begin(&scene);
            square(&mut scene, Affine::IDENTITY);
            let before = scene.encoding().draw_tags.len();
            lifted(
                &mut scene,
                Affine::IDENTITY,
                (PartKey::new(KEY, 0), Rect::new(0.0, 0.0, 10.0, 10.0)),
                Pose::faded(0.5),
                square,
            );
            assert!(recording.finish().is_empty());
            assert!(
                scene.encoding().draw_tags.len() > before,
                "drawn in place, faded"
            );
        }

        phase without_a_recording_a_part_is_drawn_in_its_pose;
        {
            let mut scene = Scene::new();
            lifted(
                &mut scene,
                Affine::IDENTITY,
                (PartKey::new(KEY, 0), Rect::new(0.0, 0.0, 10.0, 10.0)),
                Pose::faded(0.0),
                square,
            );
            assert!(
                scene.encoding().draw_tags.is_empty(),
                "an invisible part draws nothing"
            );
            lifted(
                &mut scene,
                Affine::IDENTITY,
                (PartKey::new(KEY, 0), Rect::new(0.0, 0.0, 10.0, 10.0)),
                Pose::REST,
                square,
            );
            assert!(!scene.encoding().draw_tags.is_empty());
        }
    }

    /// A part over the windows leaves the frame however much was drawn before it, so a host that
    /// draws the frame under the windows stands it above them; with nothing to take it, it is
    /// drawn where it stands.
    #[test]
    fn a_part_over_the_windows_leaves_the_frame_wherever_it_stands() {
        let mut scene = Scene::new();
        let recording = Recording::begin(&scene);
        square(&mut scene, Affine::IDENTITY);
        let before = scene.encoding().draw_tags.len();
        over_windows(
            &mut scene,
            Affine::translate((20.0, 0.0)),
            (PartKey::new(KEY, 1), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        let lifted = recording.finish();
        assert_eq!(
            scene.encoding().draw_tags.len(),
            before,
            "the frame keeps none of it"
        );
        let [part] = lifted.as_slice() else {
            panic!("one part over the windows: {}", lifted.len());
        };
        assert!(part.over_windows);
        assert_eq!(part.bounds, Rect::new(20.0, 0.0, 30.0, 10.0));
        assert_eq!(
            (part.pose.opacity, part.pose.scale, part.pose.offset),
            (1.0, 1.0, Vec2::ZERO),
            "at rest"
        );

        let mut plain = Scene::new();
        over_windows(
            &mut plain,
            Affine::IDENTITY,
            (PartKey::new(KEY, 1), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        assert!(!plain.encoding().draw_tags.is_empty(), "drawn in the frame");
    }

    /// The card catches input only where its body was drawn, even when the shell
    /// scaled, clipped and translated a cached subtree. A readout never catches it.
    #[test]
    fn banner_input_follows_the_visible_card_through_a_nested_scene() {
        let mut frame = Scene::new();
        let recording = Recording::begin(&frame);
        let ink = Rect::new(-1.0, -1.0, 11.0, 11.0);
        let card = Rect::new(0.0, 0.0, 10.0, 10.0);
        let mut child = Scene::new();
        nest_scene(&child);
        child.push_clip_layer(
            Fill::NonZero,
            Affine::IDENTITY,
            &Rect::new(4.0, -2.0, 22.0, 22.0),
        );
        with_banners_over_windows(|| {
            banner(&mut child, Affine::scale(2.0), ink, Some(card), square);
            banner(&mut child, Affine::IDENTITY, ink, None, square);
        });
        child.pop_layer();
        frame.push_clip_layer(
            Fill::NonZero,
            Affine::IDENTITY,
            &Rect::new(0.0, 0.0, 40.0, 20.0),
        );
        append_nested(&mut frame, &child, Affine::translate((10.0, 5.0)));
        frame.pop_layer();
        over_windows(
            &mut frame,
            Affine::IDENTITY,
            (PartKey::new(KEY, 3), ink),
            Pose::REST,
            square,
        );
        // Ordinary panels, including the ones on a shell's modal surfaces, stay in the frame.
        banner(&mut frame, Affine::IDENTITY, ink, Some(card), square);
        assert!(!frame.encoding().draw_tags.is_empty());
        let layers = recording.finish();
        let [visible, leaving, readout] = layers.as_slice() else {
            panic!("one layer per card and the readout");
        };
        assert_ne!(visible.key, leaving.key);
        assert!(visible.over_windows);
        assert_eq!(visible.bounds, Rect::new(14.0, 3.0, 32.0, 20.0));
        assert_eq!(visible.pointer, Some(Rect::new(14.0, 5.0, 30.0, 20.0)));
        assert!(leaving.pointer.is_none());
        assert!(readout.pointer.is_none());
    }

    /// A part over the windows drawn into a scene the frame composes later (a subtree's cache, a
    /// culled frame's widgets) leaves the frame where that scene lands, through every scene it is
    /// nested in; one drawn again before it lands is lifted once.
    #[test]
    fn a_part_over_the_windows_in_a_nested_scene_leaves_the_frame_where_it_lands() {
        let mut frame = Scene::new();
        let recording = Recording::begin(&frame);
        let mut outer = Scene::new();
        let mut inner = Scene::new();
        nest_scene(&outer);
        nest_scene(&inner);
        over_windows(
            &mut inner,
            Affine::translate((1.0, 1.0)),
            (PartKey::new(KEY, 2), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        assert!(
            inner.encoding().draw_tags.is_empty(),
            "the cache keeps none of it"
        );
        // Drawn again before it lands, as a culled frame draws its widgets again in full.
        forget_nested(&inner);
        over_windows(
            &mut inner,
            Affine::translate((1.0, 1.0)),
            (PartKey::new(KEY, 2), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        assert_eq!(
            append_nested(&mut outer, &inner, Affine::translate((4.0, 2.0))),
            1,
            "the cache carried the part: it is drawn again on every recorded frame"
        );
        assert_eq!(
            append_nested(&mut frame, &outer, Affine::translate((6.0, 3.0))),
            1
        );
        let lifted = recording.finish();
        let [part] = lifted.as_slice() else {
            panic!("the part is lifted once: {}", lifted.len());
        };
        assert!(part.over_windows);
        assert_eq!(
            part.bounds,
            Rect::new(11.0, 6.0, 21.0, 16.0),
            "where the scenes it was drawn into landed"
        );
        assert!(
            frame.encoding().draw_tags.is_empty(),
            "the frame keeps none of it"
        );

        // Outside a recording the part is drawn where it stands, and its scene carries none.
        let mut plain = Scene::new();
        let mut cache = Scene::new();
        nest_scene(&cache);
        over_windows(
            &mut cache,
            Affine::IDENTITY,
            (PartKey::new(KEY, 3), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        assert!(!cache.encoding().draw_tags.is_empty(), "drawn in place");
        assert_eq!(append_nested(&mut plain, &cache, Affine::IDENTITY), 0);
    }

    /// A part over the windows leaves the frame as the frame would have shown it: cut to the
    /// clips open around it and faded by the layers fading it, where it was drawn and where the
    /// scene it was drawn into lands.
    #[test]
    fn a_part_over_the_windows_keeps_the_clips_and_fades_around_it() {
        let mut frame = Scene::new();
        let recording = Recording::begin(&frame);
        frame.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            0.5,
            Affine::IDENTITY,
            &Rect::new(0.0, 0.0, 15.0, 15.0),
        );
        over_windows(
            &mut frame,
            Affine::translate((10.0, 0.0)),
            (PartKey::new(KEY, 4), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::faded(0.8),
            square,
        );
        let mut cache = Scene::new();
        nest_scene(&cache);
        cache.push_clip_layer(
            Fill::NonZero,
            Affine::IDENTITY,
            &Rect::new(0.0, 0.0, 4.0, 10.0),
        );
        over_windows(
            &mut cache,
            Affine::IDENTITY,
            (PartKey::new(KEY, 5), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        cache.pop_layer();
        append_nested(&mut frame, &cache, Affine::translate((2.0, 2.0)));
        frame.pop_layer();
        let lifted = recording.finish();
        let [drawn, cached] = lifted.as_slice() else {
            panic!("two parts leave the frame: {}", lifted.len());
        };
        assert_eq!(
            drawn.bounds,
            Rect::new(10.0, 0.0, 15.0, 10.0),
            "cut to the layer around it"
        );
        assert!(
            (drawn.pose.opacity - 0.4).abs() < 1e-6,
            "its own fade and the layer's: {}",
            drawn.pose.opacity
        );
        assert_eq!(
            cached.bounds,
            Rect::new(2.0, 2.0, 6.0, 12.0),
            "cut to the clip in its cache, where the cache landed, and to the frame's layer"
        );
        assert!(
            (cached.pose.opacity - 0.5).abs() < 1e-6,
            "faded by the layer the cache landed in: {}",
            cached.pose.opacity
        );
    }

    /// A part over the windows drawn inside a window the shell draws stays in that window: in its
    /// picture, and under the windows stacked over it, whether drawn into the window's own scene
    /// or a cache inside it.
    #[test]
    fn a_part_over_the_windows_inside_a_drawn_window_stays_in_its_picture() {
        let frame = Scene::new();
        let recording = Recording::begin(&frame);
        let mut picture = Scene::new();
        crate::part_paint::backdrop::nest_picture(&picture);
        over_windows(
            &mut picture,
            Affine::IDENTITY,
            (PartKey::new(KEY, 6), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        let drawn = picture.encoding().draw_tags.len();
        assert!(drawn > 0, "drawn into the window's picture");
        let mut cache = Scene::new();
        nest_scene(&cache);
        over_windows(
            &mut cache,
            Affine::IDENTITY,
            (PartKey::new(KEY, 7), Rect::new(0.0, 0.0, 10.0, 10.0)),
            Pose::REST,
            square,
        );
        append_nested(&mut picture, &cache, Affine::IDENTITY);
        assert!(
            picture.encoding().draw_tags.len() > drawn,
            "a cache inside the window lands its part in the picture too"
        );
        assert!(recording.finish().is_empty(), "nothing leaves the frame");
    }
}
