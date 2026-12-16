//! What a window's content searches in place: a query it answers itself ([`Queryable`]), a
//! document it finds in, or a list it filters. The window's bar offers search by it, and the
//! search field drives it.

use tilo_ui_base::widget::Widget;
use tilo_ui_controls::widget::search_field::{FilterCount, with_filterable};

use crate::widget::find_bar::with_findable;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InPlace {
    #[default]
    Nothing,
    Document,
    List,
    Query,
}

pub trait Queryable {
    fn query_opened(&mut self) {}

    fn set_query_text(&mut self, text: &str);

    /// Whether the frame that opened Find is still showing its results.
    fn query_current(&self) -> bool {
        true
    }

    fn enter_results(&mut self) {}

    fn query_closed(&mut self);

    fn query_count(&self) -> Option<FilterCount> {
        None
    }
}

pub fn with_queryable(widget: &mut dyn Widget, visit: &mut dyn FnMut(&mut dyn Queryable)) -> bool {
    if let Some(target) =
        tilo_ui_base::widget::capability::capability_mut::<dyn Queryable>(&mut *widget)
    {
        visit(target);
        return true;
    }
    widget
        .children_mut()
        .into_iter()
        .any(|child| with_queryable(child, visit))
}

impl InPlace {
    pub fn of(root: &mut dyn Widget) -> Self {
        if with_queryable(root, &mut |_| ()) {
            Self::Query
        } else if with_findable(root, &mut |_| ()).is_some() {
            Self::Document
        } else if with_filterable(root, &mut |_| ()) {
            Self::List
        } else {
            Self::Nothing
        }
    }
}
