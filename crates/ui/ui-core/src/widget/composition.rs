//! Concise heterogeneous layout composition for application code.

/// Build a retained [`Stack`](crate::widget::Stack) from overlapping concrete
/// child widgets.
///
/// ```
/// use tilo_ui::widget::{Spinner, Text};
///
/// let loading = tilo_ui::stack![Text::new("content"), Spinner::new()];
/// ```
#[macro_export]
macro_rules! stack {
    ($($child:expr),* $(,)?) => {{
        let layout = $crate::widget::Stack::new();
        $(let layout = layout.push(::std::boxed::Box::new($child));)*
        layout
    }};
}

#[cfg(test)]
mod tests {
    use tilo_ui_base::widget::Widget;
    use tilo_ui_controls::{widget::Button, widget::Text};

    #[test]
    fn layouts_accept_heterogeneous_or_no_children() {
        fn layouts_accept_heterogeneous_children_and_remain_concrete() {
            let column = tilo_ui_controls::column![Text::new("Title"), Button::new("save", "Save")]
                .with_gap(7.0);
            let row = tilo_ui_controls::row![Text::new("A"), Text::new("B")].no_wrap();
            let stack = crate::stack![Text::new("Back"), Text::new("Front")];

            assert_eq!(Widget::children(&column).len(), 2);
            assert_eq!(Widget::children(&row).len(), 2);
            assert_eq!(Widget::children(&stack).len(), 2);
        }

        fn empty_layouts_are_valid() {
            let column = tilo_ui_controls::column![];
            let row = tilo_ui_controls::row![];
            let stack = crate::stack![];

            assert!(Widget::children(&column).is_empty());
            assert!(Widget::children(&row).is_empty());
            assert!(Widget::children(&stack).is_empty());
        }

        layouts_accept_heterogeneous_children_and_remain_concrete();
        empty_layouts_are_valid();
    }
}
