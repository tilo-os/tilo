//! Keyboard navigation on the free canvas. Interpolate the visible rectangle in
//! canvas units so a zoom keeps the point under the centre still throughout.
use super::{
    Key, MAP_ZOOM_MAX, MAP_ZOOM_MIN, Map, MapCamera, NamedKey, OpeningCards, Rect, Size, Vec2,
    f32_of,
};
use tilo_clock::time::Instant;
use tilo_ui_base::motion::{Direction, MotionValue, ScrollTo, frame_now, input_source};

#[derive(Clone, Copy)]
pub(super) enum CameraGlide {
    Pan(ScrollTo),
    Navigation {
        frame: MotionValue<Rect>,
        width: f64,
    },
}

impl CameraGlide {
    pub(super) fn is_gliding(&self, now: Instant) -> bool {
        match self {
            Self::Pan(pan) => pan.is_gliding(now),
            Self::Navigation { frame, .. } => frame.is_moving(now),
        }
    }

    pub(super) fn sample(&self, now: Instant, zoom: f64) -> Option<MapCamera> {
        if !self.is_gliding(now) {
            return None;
        }
        match self {
            Self::Pan(pan) => pan.offset(now).map(|origin| MapCamera {
                origin: origin.to_point(),
                zoom,
            }),
            Self::Navigation { frame, width } => {
                let area = frame.get(now);
                Some(MapCamera {
                    origin: area.origin(),
                    zoom: (*width / area.width().max(f64::EPSILON))
                        .clamp(MAP_ZOOM_MIN, MAP_ZOOM_MAX),
                })
            }
        }
    }
}

impl Map {
    fn overview(&self) -> MapCamera {
        let mut bounds: Option<Rect> = None;
        let mut band: f64 = 0.;
        let laid = self.laid.borrow();
        for (key, place, _) in &self.pins {
            if self.leaving.contains(key) {
                continue;
            }
            let height = place
                .height
                .filter(|_| !place.hug)
                .or_else(|| {
                    laid.get(key)
                        .map(|r| (r.height() - place.band) / self.shown.get().zoom)
                })
                .unwrap_or(place.width / 1.6)
                .max(1.);
            let card = Rect::from_origin_size((place.x, place.y), (place.width.max(1.), height));
            bounds = Some(bounds.map_or(card, |area| area.union(card)));
            band = band.max(place.band);
        }
        let Some(area) = bounds else {
            return MapCamera::default();
        };
        let size = self.rect.size();
        let zoom = ((size.width - 48.) / area.width())
            .min((size.height - 48. - band) / area.height())
            .clamp(MAP_ZOOM_MIN, 1.);
        MapCamera {
            origin: area.center() - Vec2::new(size.width, size.height + band) / (2. * zoom),
            zoom,
        }
    }

    pub(super) fn canvas_key(&self, key: &Key) -> Option<MapCamera> {
        if *key == Key::Named(NamedKey::Home) {
            let size = Size {
                width: f32_of(self.rect.width()),
                height: f32_of(self.rect.height()),
            };
            return Some(
                OpeningCards::from_places(&self.pin_places.borrow())
                    .and_then(|cards| cards.camera(size, self.neighbours.is_some()))
                    .unwrap_or_default(),
            );
        }
        let Key::Character(text) = key else {
            return None;
        };
        let mut camera = self.camera;
        let factor = match text.as_str() {
            "f" | "F" | "!" => return Some(self.overview()),
            "+" | "=" => 1.25,
            "-" => 0.8,
            "0" => 1. / camera.zoom,
            _ => return None,
        };
        camera.zoom_about(self.rect.origin(), self.rect.center(), factor);
        Some(camera)
    }

    pub(super) fn navigate(&mut self, camera: MapCamera) {
        if self.camera.same(camera) {
            return;
        }
        let width = self.rect.width().max(1.);
        let height = self.rect.height().max(1.);
        let viewport = |cam: MapCamera| {
            Rect::from_origin_size(cam.origin, (width / cam.zoom, height / cam.zoom))
        };
        let mut frame = match self.glide {
            Some(CameraGlide::Navigation { frame, width: old }) if (old - width).abs() < 0.01 => {
                frame
            }
            _ => MotionValue::new(viewport(self.shown.get())),
        };
        let now = frame_now();
        frame.set(
            viewport(camera),
            ScrollTo::SPEC.timing(Direction::Enter, self.motion, input_source()),
            now,
        );
        self.camera_moved(camera);
        self.glide = Some(CameraGlide::Navigation { frame, width });
        self.step_camera(now);
    }
}
