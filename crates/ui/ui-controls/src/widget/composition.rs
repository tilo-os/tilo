//! Concise heterogeneous layout composition for application code: a column or a row of
//! concrete child widgets.

/// Build a retained [`Column`](crate::widget::Column) from concrete child
/// widgets without repeating `push(Box::new(...))`.
///
/// The result is still a `Column`, so its normal layout modifiers remain
/// chainable.
///
/// ```
/// use tilo_ui_base::tokens::TextRole;
/// use tilo_ui_controls::widget::{Text, TextInput};
///
/// let form = tilo_ui_controls::column![
///     Text::new("profile-title").with_role(TextRole::Title),
///     TextInput::local().with_accessible_name("profile-name-label"),
/// ]
/// .with_gap(12.0);
/// ```
#[macro_export]
macro_rules! column {
    ($($child:expr),* $(,)?) => {{
        let layout = $crate::widget::Column::new();
        $(let layout = layout.push(::std::boxed::Box::new($child));)*
        layout
    }};
}

/// Build a retained [`Row`](crate::widget::Row) from concrete child widgets.
///
/// ```
/// use tilo_ui_controls::widget::{Button, Text};
///
/// let actions = tilo_ui_controls::row![
///     Text::new("status-ready"),
///     Button::new("save", "save-label"),
/// ];
/// ```
#[macro_export]
macro_rules! row {
    ($($child:expr),* $(,)?) => {{
        let layout = $crate::widget::Row::new();
        $(let layout = layout.push(::std::boxed::Box::new($child));)*
        layout
    }};
}
