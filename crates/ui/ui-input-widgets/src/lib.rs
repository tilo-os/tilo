//! Input widgets: the on-screen key pad and keyboard map, colour, number, radio, enum, person, time and picture fields, shortcut recording, links and the live clocks. A window builds these beside the toolkit's components, and codes that take input reach them here rather than through `tilo-ui`.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::doc_markdown,
    clippy::indexing_slicing,
    clippy::manual_midpoint,
    clippy::many_single_char_names,
    clippy::map_unwrap_or,
    clippy::or_fun_call,
    clippy::redundant_closure,
    clippy::redundant_closure_for_method_calls,
    clippy::significant_drop_tightening,
    clippy::similar_names,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::unchecked_time_subtraction,
    clippy::unnecessary_literal_bound,
    clippy::useless_conversion,
    reason = "the arithmetic, casts and indexing this widget does are its own"
)]
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        clippy::float_cmp,
        clippy::string_slice,
        clippy::unreachable,
        reason = "in a test these are the assertion, not a hazard"
    )
)]

pub mod clock;
pub mod color_picker;
pub mod countdown;
pub mod enum_field;
pub mod keyboard_map;
pub mod link;
pub mod markdown_input;
pub mod money;
pub mod number_input;
pub mod person_field;
pub mod picture_choice;
pub mod radio_group;
pub mod relative_time;
pub mod shortcut_recorder;
pub mod time_field;
pub mod timer;

pub use {
    clock::ClockProps, clock::ClockReading, clock::WallClock, clock::reading as clock_reading,
};
pub use {
    color_picker::ColorPicker, color_picker::ColorPickerOutcome, color_picker::ColorPickerProps,
};
pub use {
    countdown::Countdown, countdown::CountdownProps, countdown::CountdownReading,
    countdown::reading as countdown_reading,
};
pub use {enum_field::EnumField, enum_field::EnumFieldProps, enum_field::EnumOptionProps};
pub use {
    keyboard_map::KeyboardMap, keyboard_map::KeyboardMapInput, keyboard_map::KeyboardMapKey,
    keyboard_map::KeyboardMapSelection,
};
pub use {link::Link, link::LinkProps};
pub use {money::Money, money::MoneyProps};
pub use {
    number_input::NumberInput, number_input::NumberInputProps, number_input::NumberStepperFace,
    number_input::StepperPart,
};
pub use {person_field::PersonField, person_field::PersonFieldProps};
pub use {
    picture_choice::ColourFilter, picture_choice::Picture, picture_choice::PictureChoice,
    picture_choice::PictureChoiceProps, picture_choice::PictureKind, picture_choice::PictureOption,
    picture_choice::PictureOptionProps, picture_choice::TouchpadGesture,
};
pub use {
    radio_group::RadioGroup, radio_group::RadioGroupProps, radio_group::RadioOption,
    radio_group::RadioProps,
};
pub use {
    relative_time::RelativeTime, relative_time::TimeProps, relative_time::clock_text,
    relative_time::next_change, relative_time::relative_text,
};
pub use {shortcut_recorder::ShortcutRecorder, shortcut_recorder::ShortcutRecorderProps};
pub use {time_field::TimeField, time_field::TimeFieldProps};
pub use {timer::Timer, timer::TimerProps, timer::set_window_shown, timer::window_shown};

include!(concat!(env!("OUT_DIR"), "/component_registry.rs"));

/// The widgets this crate describes, which a window builds by name beside the toolkit's
/// (`tilo_ui::component_catalogue::TOOLKIT`).
pub static COMPONENTS: tilo_ui_base::component::Set = tilo_ui_base::component::Set {
    entries: generated_entries,
    parts: GENERATED_PARTS,
    enums: input_enums,
};

fn input_enums() -> Vec<tilo_ui_base::component::EnumDescription> {
    vec![]
}

impl tilo_ui::widget::FormControl for NumberInput {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl tilo_ui::widget::FormControl for ColorPicker {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}
