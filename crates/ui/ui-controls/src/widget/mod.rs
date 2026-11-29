//! The controls' widgets: each one's module, and what it exports.

mod composition;
#[cfg(any(test, feature = "test-support"))]
pub mod test_controls;
#[cfg(any(test, feature = "test-support"))]
pub use {test_controls::Unattached, test_controls::test_value_action_binding};
/// What a widget publishes as resources, and the walk that runs a control's queued intent
/// against them.
pub mod resources;
pub use resources::ActionDirectoryResourcePage;
pub mod button;
pub mod search_request;
pub use {
    button::Button, button::ButtonFace, button::ButtonProps, button::ButtonRole,
    button::REST_BORDER_WIDTH, button::face_colors, button::focus_ring_reach,
};
pub mod control_size;
pub use control_size::ControlSize;
pub mod bool_control;
pub use bool_control::BoolAction;
pub mod checkbox;
pub use {
    checkbox::CheckGlyph, checkbox::CheckMotion, checkbox::CheckPose, checkbox::Checkbox,
    checkbox::CheckboxFace, checkbox::CheckboxProps,
};
pub mod column;
pub use column::Column;
pub(crate) mod flow;
pub mod row;
pub use row::Row;
pub mod container;
pub use container::Container;
pub mod text;
pub use {text::Text, text::TextProps};
pub mod text_input;
pub use {
    text_input::AccessoryAction, text_input::FieldFace, text_input::MessageTone,
    text_input::PlaceholderFit, text_input::PromptFit, text_input::SpanHighlighter,
    text_input::SpellingMenu, text_input::TextActionRequest, text_input::TextActionResult,
    text_input::TextInput, text_input::TextInputKind, text_input::TextInputProps,
    text_input::paint_invalid_edge, text_input::paint_preedit_underline,
};
pub mod code_editor;
pub use {
    code_editor::CodeEditor, code_editor::CodeEditorProps, code_editor::Highlighter,
    code_editor::HlState, code_editor::Language, code_editor::LineSpans, code_editor::Span,
    code_editor::TokenKind,
};
pub mod autocomplete;
pub mod filter_chip;
pub use {
    autocomplete::Autocomplete, autocomplete::AutocompleteOutcome, autocomplete::AutocompleteProps,
    autocomplete::CheckColumn, autocomplete::Suggester, autocomplete::Suggestion,
    autocomplete::SuggestionList, autocomplete::SuggestionProps,
};
pub mod mention_picker;
pub use {mention_picker::MentionCandidate, mention_picker::MentionQuery};
pub mod completion;
pub mod completion_card;
pub mod text_completion;
pub use {text_completion::EmojiQuery, text_completion::TextCompletion};
pub mod scrollbar;
pub use {scrollbar::PressOutcome, scrollbar::Scrollbar, scrollbar::TrackMark};
pub mod scroll_region;
pub use scroll_region::ScrollRegion;
pub use scrollbar::BarFade;
pub mod context_menu;
pub mod floating_list;
pub use {
    floating_list::FloatingList, floating_list::FloatingMetrics, floating_list::FloatingRow,
    floating_list::RowState,
};
pub mod floating_surface;
pub use {
    context_menu::ContextMenu, context_menu::MenuButton, context_menu::MenuButtonProps,
    context_menu::MenuItem, context_menu::MenuItemProps, context_menu::MenuPick,
    context_menu::note_shift, context_menu::shift_held, context_menu::shift_skips_confirmation,
};
pub mod send_to;
pub use {send_to::SendToBox, send_to::SendToFocus};
pub mod progress_bar;
pub use {
    progress_bar::ProgressBar, progress_bar::ProgressBarFace, progress_bar::ProgressBarProps,
};
pub mod spinner;
pub use {spinner::Spinner, spinner::SpinnerProps};
pub mod shown;
pub use {shown::InState, shown::InStateProps};
pub mod popover;
pub use {
    popover::PanelAlign, popover::Popover, popover::PopoverButton, popover::PopoverPrompt,
    popover::PopoverSide,
};
pub mod badge;
pub mod emoji_glyph;
pub use {badge::Badge, badge::BadgeContent, badge::BadgeFace, badge::BadgeProps};
pub mod gauge;
pub use {
    gauge::BarGauge, gauge::BarGaugeProps, gauge::GaugeReading, gauge::GaugeStyle,
    gauge::GaugeThresholds, gauge::ProgressRing, gauge::ProgressRingFace, gauge::ProgressRingProps,
    gauge::ProgressRingSize, gauge::RingReading,
};
/// What makes a composite one pressable target: its press, its bound action and the controls it
/// publishes, for a widget above the toolkit as for the toolkit's own rows and cards.
pub mod activation;
pub mod dismissal;
#[cfg(feature = "model")]
#[cfg(feature = "model")]
pub use activation::take_presses;
pub use {activation::Interaction, activation::paint_disabled, activation::paint_focus_ring};
pub mod transport;
pub use {transport::TransportControl, transport::TransportFace};
pub mod arrival_face;
pub use {arrival_face::ArrivalFace, arrival_face::skeleton_tone};
pub mod search_field;
pub use {
    search_field::FilterCount, search_field::Filterable, search_field::Filtered,
    search_field::SearchField, search_field::apply_filter, search_field::sync_filter,
    search_field::with_filterable,
};
pub mod chip;
pub use {
    chip::Chip, chip::ChipColors, chip::ChipFace, chip::ChipLead, chip::ChipProps, chip::ChipStyle,
    chip::REFERENCE_LEAD,
};

/// The widget modules' own surfaces: what a widget's tests saw as `super::*` while they lived
/// inside it. The tests that drive the app runner live in `tilo-ui-app` now, and reach the same
/// items here; nothing outside a test builds against this.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod internals {
    pub mod scroll_region {
        pub use crate::widget::scroll_region::*;
    }
    pub mod text_input {
        pub use crate::widget::text_input::*;
    }
    pub mod chip {
        pub use crate::widget::chip::*;
    }
    pub mod text {
        pub use crate::widget::text::assert_glyph_run_centred_in_band;
    }
}
