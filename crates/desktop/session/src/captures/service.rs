//! The capture studio as the session's services publish it: the resource its
//! actions are called on, and the reading a view shows it by.
//!
//! The service answers the actions on the studio's own surface, as the bar's
//! controls ask them, so a key, the palette, an agent and a script take the same
//! path a press does, and an action that cannot be carried out refuses at the
//! call. What it publishes is one
//! resource with one reading ([`Shown`]), which the studio's view follows: the
//! bar is up, what it kept, what it is recording, and what came of a send, never
//! a copy the view could change.

use serde_json::Value;
use tilo_actions::{ActionOutput, ApiError, ResourceSpec};
use tilo_service::{Service, Started, decode, reading};

use crate::captures::layer::Layer;
use crate::captures::link::Studio;
use crate::captures::resource::{CaptureEffect, RESOURCE, resource_spec};
use crate::captures::shown::{Shown, shown};

use std::cell::RefCell;
use std::rc::Rc;

/// The studio's resource and its reading, as the session's services publish
/// them.
pub(crate) struct CapturesService {
    studio: Studio,
    /// The surface the actions run on: the bar the session draws.
    layer: Rc<RefCell<Layer>>,
}

impl CapturesService {
    /// The service publishing `studio`'s resource and reading, its actions run
    /// on `layer`.
    pub(crate) const fn new(studio: Studio, layer: Rc<RefCell<Layer>>) -> Self {
        Self { studio, layer }
    }

    /// What the studio shows now.
    fn shown(&self) -> Shown {
        let mut reading = shown(
            &self.studio.link().scene(),
            self.studio.presentation(),
            &self.studio.link().choice(),
        );
        reading.markup = self.layer.borrow().markup_shown();
        reading
    }
}

impl Service for CapturesService {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![resource_spec()]
    }

    /// What a view of the studio reads: one reading, said as kinds and values.
    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE).then(|| reading(&self.shown()))
    }

    /// An action asked of the studio runs on its bar, as the bar's own controls
    /// ask it: an action that cannot be carried out says why to its caller.
    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let effect = decode::<CaptureEffect>(&self.resources(), resource, action, arguments)?;
        self.layer
            .borrow_mut()
            .effect(effect)
            .map_err(|reason| ApiError::Refused {
                code: "refused".to_owned(),
                reason,
            })?;
        Ok(Started::Done(ActionOutput::default()))
    }
}
