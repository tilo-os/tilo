//! A location field keeps its real selection and editable text when showing a short site name.
use super::{Accessory, AccessoryAction, TextInput, TextInputKind};
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_render::TextStyle;
use vello::kurbo::Affine;

pub(super) struct WebAddress {
    pub(super) loaded: String,
    site: Option<String>,
}

impl TextInput {
    pub(super) fn set_web_address(&mut self, loaded: Option<String>, inset_buttons: bool) {
        self.inset_buttons = inset_buttons;
        let loaded = loaded.filter(|_| !self.holds_secret() && !self.multiline && !self.mono);
        if self.web_address.as_ref().map(|a| &a.loaded) == loaded.as_ref() {
            return;
        }
        self.web_address = loaded.map(|loaded| WebAddress {
            site: tilo_ui_base::uri::web_address_label(&loaded),
            loaded,
        });
        if self.web_address.is_some() {
            self.set_kind(TextInputKind::Url);
            self.accessory = Some(Accessory {
                icon: tilo_ui_base::icons::Icon::X,
                name: "window-toolbar-cancel-address".to_owned(),
                action: AccessoryAction::Cancel,
                hovered: false,
            });
        } else if self.kind == TextInputKind::Url {
            self.set_kind(TextInputKind::default());
            self.accessory = None;
        }
    }

    /// Never abbreviate an unfinished edit, a search, a failed destination or a secret.
    pub(super) fn resting_site(&self) -> Option<&str> {
        let address = self.web_address.as_ref()?;
        if self.is_focused || self.holds_secret() || self.text != address.loaded {
            return None;
        }
        address.site.as_deref()
    }

    // Only the unfocused label is drawn here. The field still owns focus, keyboard, clipboard,
    // input method, text selection and accessibility, all in the full address's coordinates.
    pub(super) fn draw_site(&self, ctx: &mut PaintCtx<'_>, site: &str, y: f64) {
        let PaintCtx {
            scene,
            transform,
            text,
            theme,
        } = ctx.reborrow();
        let style = TextStyle::new(self.effective_font_size()).with_family(self.role_family());
        let room = self.text_width(theme);
        let label = site_that_fits(site, |s| {
            f64::from(text.measure_style(s, None, &style).0) <= room
        });
        if label.is_empty() {
            return;
        }
        let width = f64::from(text.measure_style(&label, None, &style).0);
        let x = self.rect.center().x - width / 2.0;
        let ink = if self.effectively_disabled() {
            theme.text_dim
        } else {
            theme.text_primary
        };
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "Affine transform composition over f64 screen coordinates"
        )]
        let origin = transform * Affine::translate((x, y));
        text.draw_style(scene, &label, ink, origin, None, &style);
    }
}

/// Keep the end of the actual host, never just a misleading subdomain. The URL parser emits
/// ASCII hosts, so every cut is a character boundary. HTTP stays explicit even on a phone.
fn site_that_fits(site: &str, mut fits: impl FnMut(&str) -> bool) -> String {
    if fits(site) {
        return site.to_owned();
    }
    let (prefix, host) = site
        .strip_prefix("http://")
        .map_or(("", site), |host| ("http://", host));
    let candidate = |start| format!("{prefix}…{}", host.get(start..).unwrap_or_default());
    let (mut lo, mut hi) = (0, host.len());
    while lo < hi {
        let mid = lo.midpoint(hi);
        if fits(&candidate(mid)) {
            hi = mid;
        } else {
            lo = mid.saturating_add(1);
        }
    }
    let shown = candidate(lo);
    if fits(&shown) {
        shown
    } else if fits("…") {
        "…".to_owned()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::text_input::TextInputProps;
    use tilo_ui_base::component::Described;
    use tilo_ui_base::widget::Widget;

    #[test]
    fn a_location_is_edited_in_full_and_a_draft_is_never_an_origin() {
        let url = "https://islands.example/route?via=port#tomorrow";
        let mut field = TextInput::from_props(
            "address",
            TextInputProps {
                web_address: Some(url.into()),
                ..TextInputProps::default()
            },
        );
        field.set_text(url);
        assert_eq!(field.resting_site(), Some("islands.example"));
        assert!(tilo_ui_base::widget::keyboard_entry_rank(&field).is_none());
        assert!(Widget::is_focusable(&field));
        assert_eq!(field.kind(), TextInputKind::Url);
        assert!(!field.spellcheck_enabled());
        let mut target = None;
        let mut handled = false;
        field.handle_left_press(
            Default::default(),
            &mut target,
            taffy::NodeId::new(1),
            &mut handled,
        );
        assert!(handled && target.is_some());
        Widget::set_focus(&mut field, true);
        assert_eq!(field.resting_site(), None);
        assert_eq!(field.selection_range(), Some((0, url.len())));
        assert_eq!(field.value(), url);
        field.set_text("https://islands.example/unsubmitted");
        Widget::set_focus(&mut field, false);
        assert_eq!(field.resting_site(), None);
        assert!(tilo_ui_base::widget::keyboard_entry_rank(&field).is_none());
        field.set_text(url);
        assert_eq!(field.resting_site(), Some("islands.example"));
        assert!(field.set_props(TextInputProps {
            web_address: Some(String::new()),
            ..TextInputProps::default()
        }));
        field.set_text("");
        assert!(tilo_ui_base::widget::keyboard_entry_rank(&field).is_some());
        assert!(field.set_props(TextInputProps::default()));
        assert_eq!(field.kind(), TextInputKind::Prose);
        assert_eq!(field.resting_site(), None);
    }

    #[test]
    fn a_narrow_location_retains_the_host_suffix_and_http_warning() {
        let shown = site_that_fits("http://good.example.other.test:8080", |s| {
            s.chars().count() <= 23
        });
        assert_eq!(shown, "http://…other.test:8080");
        assert_eq!(
            site_that_fits("subdomain.islands.example", |s| s.chars().count() <= 16),
            "…islands.example"
        );
        assert_eq!(
            site_that_fits("http://x.test", |s| s.chars().count() <= 2),
            "…"
        );
    }
}
