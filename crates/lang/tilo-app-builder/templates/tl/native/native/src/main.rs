//! The package's native part: a shape drawn on the GPU in its own window, in the colour of the
//! package's `Shape`, breathing slowly. A press on it runs the package's `change_colour` action.
//!
//! It holds nothing of its own: the shape is the package's record, which it follows over the link
//! the device gave it, and every change is one of the package's actions, with history and undo.

use tilolang_native::{Frame, Link, Part, Record};

/// The app this is the native part of.
const APP: &str = "so.tilo.template.native";

/// What the part draws: the shape's hue, as the package's record has it.
struct Shapes {
    hue: f64,
}

impl Part for Shapes {
    fn follow(&mut self, record: &Record) {
        if let Some(hue) = record.number("hue") {
            self.hue = hue;
        }
    }

    fn draw(&mut self, frame: &mut Frame<'_>) {
        frame.clear(tilolang_native::hue(self.hue, frame.seconds));
    }

    fn press(&mut self, link: &Link, _at: (f64, f64)) {
        if let Err(why) = link.act("change_colour", &tilolang_native::serde_json::json!({})) {
            eprintln!("the colour did not change: {why}");
        }
    }
}

fn main() -> Result<(), String> {
    tilolang_native::run(APP, "Shapes", Shapes { hue: 0.0 })
}
