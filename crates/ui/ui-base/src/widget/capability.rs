//! Capabilities: behaviour a widget takes part in beyond pixels and input.
//!
//! A layer above the toolkit (collaboration, history, fullscreen, native
//! views, …) defines a capability as a trait and reaches a widget's
//! implementation through [`capability`] / [`capability_mut`]. A widget
//! declares what it provides in one line inside its `impl Widget`:
//!
//! ```ignore
//! impl Widget for Player {
//!     crate::provides!(dyn FullscreenProvider, dyn Continuable);
//!     // ...
//! }
//! ```
//!
//! A widget that provides nothing needs nothing: the [`Widget`] defaults
//! answer every request with `None`. A wrapper passes requests to the widget
//! it wraps by calling its `provide`/`provide_mut`.

use std::any::Any;
use std::marker::PhantomData;
use std::ptr::NonNull;

use super::Widget;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// Navigation that leaves immersive reading controls hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingNavigation {
    Backward,
    Forward,
    Start,
    End,
}

impl ReadingNavigation {
    /// Leave system shortcuts and selection key combinations to the host.
    #[must_use]
    pub fn from_key(key: &Key, modifiers: ModifiersState) -> Option<Self> {
        let Key::Named(key) = key else { return None };
        if modifiers == ModifiersState::SHIFT && *key == NamedKey::Space {
            return Some(Self::Backward);
        }
        if !modifiers.is_empty() {
            return None;
        }
        match key {
            NamedKey::ArrowLeft | NamedKey::ArrowUp | NamedKey::PageUp => Some(Self::Backward),
            NamedKey::ArrowRight
            | NamedKey::ArrowDown
            | NamedKey::PageDown
            | NamedKey::Space
            | NamedKey::Enter => Some(Self::Forward),
            NamedKey::Home => Some(Self::Start),
            NamedKey::End => Some(Self::End),
            _ => None,
        }
    }
}

/// A surface that can be read with the window controls out of sight.
/// The page keeps its measure while the surrounding controls fade.
pub trait ReadingSurface: Widget {
    /// The page bounds and paper while the reader allows distraction-free reading.
    fn reading_surface(&self) -> Option<(vello::kurbo::Rect, vello::peniko::Color)>;

    /// The shell extends the paper into the margins. They accept wheel
    /// movement without extending the hit targets for text or taps.
    fn set_reading_paper(&self, _paper: vello::kurbo::Rect) {}

    /// A completed tap asks the shell to toggle the controls. The surface owns
    /// gesture recognition so a drag across the centre cannot toggle them.
    fn take_reading_toggle(&self) -> bool {
        false
    }
}

/// A control that can stand in a narrower form than its natural width — a strip of choices that
/// folds into a picker of the choice it shows. A row that holds one keeps it, making place for the
/// width it stands in rather than naming it in a menu of actions, which a control is not: a menu
/// row that runs nothing is no way to reach it.
pub trait Narrows: Widget {
    /// The width this control stands in when it has less room than its natural form takes, or
    /// `None` when it has no narrower form.
    fn narrow_width(&self) -> Option<f64>;
}

pub struct Request<'a, 'r> {
    slot: &'r mut dyn Any,
    widget: PhantomData<&'a mut ()>,
}

impl<'a> Request<'a, '_> {
    pub fn wants<T: ?Sized + 'static>(&self) -> bool {
        self.slot.is::<Option<NonNull<T>>>()
    }

    pub fn provide<T: ?Sized + 'static>(&mut self, value: &'a T) -> &mut Self {
        if let Some(slot) = self.slot.downcast_mut::<Option<NonNull<T>>>() {
            *slot = Some(NonNull::from(value));
        }
        self
    }
}

pub struct RequestMut<'a, 'r> {
    slot: &'r mut dyn Any,
    widget: PhantomData<&'a mut ()>,
}

impl<'a> RequestMut<'a, '_> {
    pub fn wants<T: ?Sized + 'static>(&self) -> bool {
        self.slot.is::<Option<NonNull<T>>>()
    }

    pub fn provide<T: ?Sized + 'static>(&mut self, value: &'a mut T) {
        if let Some(slot) = self.slot.downcast_mut::<Option<NonNull<T>>>() {
            *slot = Some(NonNull::from(value));
        }
    }
}

pub fn capability<T: ?Sized + 'static>(widget: &(impl Widget + ?Sized)) -> Option<&T> {
    let mut slot: Option<NonNull<T>> = None;
    widget.provide(&mut Request {
        slot: &mut slot,
        widget: PhantomData,
    });
    // SAFETY: `provide` could only store a reference borrowed from `widget`
    // for as long as the borrow passed in (the request carries that
    // lifetime), so the pointer is valid and shared for the returned borrow.
    slot.map(|pointer| unsafe { pointer.as_ref() })
}

pub fn capability_mut<T: ?Sized + 'static>(widget: &mut (impl Widget + ?Sized)) -> Option<&mut T> {
    let mut slot: Option<NonNull<T>> = None;
    widget.provide_mut(&mut RequestMut {
        slot: &mut slot,
        widget: PhantomData,
    });
    // SAFETY: `provide_mut` could only store a reborrow of the exclusive
    // widget borrow passed in, for that borrow's lifetime, and it consumed the
    // borrow, so the pointer is valid and unaliased for the returned borrow.
    // A second answer replaces the first, so only one reborrow is returned.
    slot.map(|mut pointer| unsafe { pointer.as_mut() })
}

/// Declare the capabilities a widget provides, inside its `impl Widget`:
/// `provides!(dyn FullscreenProvider, dyn Continuable);`
///
/// A wrapper that provides some capabilities itself and passes every other
/// request to the widget in one of its fields names that field:
/// `provides!(dyn CommittedActions; inner = content);`, and a
/// [`Decorator`](super::Decorator) passes them to the widget it decorates:
/// `provides!(dyn CommittedActions; decorated);`
///
/// Capabilities may carry conditional compilation attributes, so a platform-only
/// implementation need not be compiled or advertised on other targets:
/// `provides!(#[cfg(not(target_family = "wasm"))] dyn NativeCapability);`
#[macro_export]
macro_rules! provides {
    (@each [$($(#[$attribute:meta])* $capability:ty),+] $rest:tt) => {
        fn provide<'a>(&'a self, request: &mut $crate::widget::capability::Request<'a, '_>) {
            $(
                $(#[$attribute])*
                if request.wants::<$capability>() {
                    request.provide::<$capability>(self);
                    return;
                }
            )+
            $crate::provides!(@rest self request provide inner $rest);
        }

        fn provide_mut<'a>(
            &'a mut self,
            request: &mut $crate::widget::capability::RequestMut<'a, '_>,
        ) {
            $(
                $(#[$attribute])*
                if request.wants::<$capability>() {
                    request.provide::<$capability>(self);
                    return;
                }
            )+
            $crate::provides!(@rest self request provide_mut inner_mut $rest);
        }
    };
    (@rest $self:ident $request:ident $provide:ident $inner:ident {}) => {};
    (@rest $self:ident $request:ident $provide:ident $inner:ident { decorated }) => {
        $self.$inner().$provide($request)
    };
    (@rest $self:ident $request:ident $provide:ident $inner:ident { $field:ident }) => {
        $self.$field.$provide($request)
    };
    ($($(#[$attribute:meta])* $capability:ty),+ $(,)?) => {
        $crate::provides!(@each [$($(#[$attribute])* $capability),+] {});
    };
    ($($(#[$attribute:meta])* $capability:ty),+ ; inner = $field:ident) => {
        $crate::provides!(@each [$($(#[$attribute])* $capability),+] { $field });
    };
    ($($(#[$attribute:meta])* $capability:ty),+ ; decorated) => {
        $crate::provides!(@each [$($(#[$attribute])* $capability),+] { decorated });
    };
}
