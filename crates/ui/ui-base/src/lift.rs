//! Parts of a frame the host composites itself. A part that only fades, grows or moves while it shows
//! the same thing (the overview's ground coming up, its panel rising into place) costs a whole raster
//! of everything it covers on every frame when its pose is drawn into the frame. Everywhere else
//! ([`lifted`] outside a recording) the part is drawn into the frame in its pose, as it always was: the
//! widget draws it one way.
//!
//! A part over the windows ([`over_windows`]) leaves the frame wherever it is drawn, a scene the
//! frame composes later included: a subtree's cache, or the widgets of a frame that draws only its
//! damage ([`nest_scene`], [`append_nested`]). It reaches the frame where that scene lands.

use std::cell::RefCell;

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
        };
        RECORDING.with(|slot| {
            if let Some(active) = slot.borrow_mut().as_mut() {
                active.lifted.push(lifted);
            }
        });
        return;
    }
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

/// Draw a part that stands over the windows wherever the frame stands (other people's pointers
/// over the window each is on, the readout a key raises): `draw` paints it with the transform it
/// is handed, inside `bounds` (in the coordinates `transform` maps from). A host whose frame is
/// drawn under the windows (a shell's) composites the part above them, whatever scene of the
/// frame it was drawn into; everywhere else it is drawn into the frame where it stands, over what
/// was drawn before it.
pub fn over_windows(
    scene: &mut Scene,
    transform: Affine,
    (key, bounds): (PartKey, Rect),
    draw: impl FnOnce(&mut Scene, Affine),
) {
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
        draw(scene, transform);
        return;
    };
    let mut layer = Box::new(Scene::new());
    if crate::scene_parts::is_tracked(scene) {
        crate::scene_parts::track(&layer);
    }
    draw(&mut layer, transform);
    let lifted = Lifted {
        key,
        bounds: transform.transform_rect_bbox(bounds),
        pose: Pose::REST,
        scene: layer,
        parts: None,
        over_windows: true,
    };
    RECORDING.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            match nested {
                None => active.lifted.push(lifted),
                Some(nested) => active.pending.push((nested, lifted)),
            }
        }
    });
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
/// drawn again.
pub fn forget_nested(child: &Scene) {
    let address = std::ptr::from_ref(child) as usize;
    RECORDING.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            active.pending.retain(|(known, _)| *known != address);
        }
    });
}

/// `child` was appended to `scene` with `transform`: the parts over the windows drawn into it
/// since [`nest_scene`] stand where it landed, lifted out of the frame when `scene` is the frame
/// or waiting in `scene` when that is nested in turn, and drawn over `scene` otherwise. Returns
/// how many parts `child` carried. A cache that carried any must be drawn again on every recorded
/// frame: reused, it lifts none of them.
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
    for (_, mut part) in carried {
        let mut moved = Box::new(Scene::new());
        if crate::scene_parts::is_tracked(&part.scene) {
            crate::scene_parts::track(&moved);
        }
        moved.append(&part.scene, Some(transform));
        part.scene = moved;
        part.bounds = transform.transform_rect_bbox(part.bounds);
        part.pose = part.pose.mapped(transform);
        if root || parent_nested {
            RECORDING.with(|slot| {
                if let Some(active) = slot.borrow_mut().as_mut() {
                    if root {
                        active.lifted.push(part);
                    } else {
                        active.pending.push((parent, part));
                    }
                }
            });
        } else {
            scene.append(&part.scene, None);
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
        assert_eq!(part.pose, Pose::REST);

        let mut plain = Scene::new();
        over_windows(
            &mut plain,
            Affine::IDENTITY,
            (PartKey::new(KEY, 1), Rect::new(0.0, 0.0, 10.0, 10.0)),
            square,
        );
        assert!(!plain.encoding().draw_tags.is_empty(), "drawn in the frame");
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
            square,
        );
        assert!(!cache.encoding().draw_tags.is_empty(), "drawn in place");
        assert_eq!(append_nested(&mut plain, &cache, Affine::IDENTITY), 0);
    }
}
