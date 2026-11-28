//! The session's sensors, read on the runtime: a reading is asked for at the pace its policy needs,
//! and the loop only takes what landed, so nothing here walks `/sys` on the loop.

use std::path::Path;
use std::sync::Arc;

use os_actions::orientation::{self, AccelSample};

use crate::off_loop::{Pending, Wake};

/// A sensor's readings, each `None` when a read found nothing (a machine without the sensor).
pub(crate) type Sensor<T> = Pending<(), Option<T>>;

/// Ask the blocking pool for a reading of the light in the room.
pub(crate) fn light(sensor: &Sensor<f32>, wake: &Wake) {
    let _ = sensor.ask(
        (),
        async {
            tokio::task::spawn_blocking(os_actions::ambient_lux)
                .await
                .ok()
                .flatten()
        },
        Arc::clone(wake),
    );
}

/// Ask the blocking pool which way up the device is held, from the sensor under `device`.
pub(crate) fn accel(sensor: &Sensor<AccelSample>, device: &Path, wake: &Wake) {
    let device = device.to_owned();
    let read = async move {
        tokio::task::spawn_blocking(move || orientation::read_accel(&device))
            .await
            .ok()
            .flatten()
    };
    let _ = sensor.ask((), read, Arc::clone(wake));
}

/// The reading that landed since the loop last took one, `None` when a read found nothing.
pub(crate) fn taken<T: Send + 'static>(sensor: &Sensor<T>) -> Option<T> {
    sensor.take().pop().and_then(|((), reading)| reading)
}
