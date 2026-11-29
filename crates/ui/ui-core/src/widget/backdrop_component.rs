//! [`Backdrop`] as a described component.

use tilo_ui_base::{component::Component, component::Described};

use super::{Backdrop, Ground};

tilo_ui_base::choice!(crate::widget::backdrop::Ground, "BackdropGround", {
    Wallpaper => "wallpaper",
    Trusted => "trusted",
    Scrim => "scrim",
    SignIn => "sign_in",
});

/// What stands under everything a view draws: the shell's wallpaper, the ground of a surface the
/// system itself draws before anything else (setup), a scrim that dims what it covers, or the
/// artwork a person signs in on (the lock screen).
#[derive(Component)]
#[component(name = "Backdrop", role = "Image", label = "label")]
pub struct BackdropProps {
    /// What it shows, for assistive technology; empty reads as nothing.
    #[component(data)]
    pub label: Option<String>,
    /// Which ground it is: the wallpaper unless said.
    pub ground: Option<Ground>,
    /// Whether the ground takes the press it was given now.
    pub enabled: bool,
    /// Why it cannot be pressed now, where the label does not say (an action whose requirement
    /// does not hold): read as its description beside the name it announces.
    pub description: Option<String>,
    /// The ground was pressed where nothing over it took the press. Without it the backdrop takes
    /// no press.
    #[component(event(press))]
    pub press: tilo_ui_base::component::Event,
}

impl Default for BackdropProps {
    fn default() -> Self {
        Self {
            label: None,
            ground: None,
            enabled: true,
            description: None,
            press: tilo_ui_base::component::Event::None,
        }
    }
}

impl Described for Backdrop {
    type Props = BackdropProps;

    fn from_props(key: &str, props: BackdropProps) -> Self {
        // The ground has no control face to dim, so a reason it cannot be pressed now has no
        // paint of its own: assistive technology reads it from the node the view declared.
        let BackdropProps {
            ground,
            enabled,
            description: _,
            press,
            ..
        } = props;
        let mut backdrop = Self::new().with_ground(ground.unwrap_or_default());
        backdrop.press =
            tilo_ui_controls::widget::activation::Activation::new(format!("{key}/press"))
                .keeping_focus();
        backdrop.press.set_event(press);
        backdrop.press.state.disabled = !enabled;
        backdrop
    }

    fn set_props(&mut self, props: BackdropProps) -> bool {
        self.ground = props.ground.unwrap_or_default();
        self.press.set_event(props.press);
        self.press.state.disabled = !props.enabled;
        true
    }
}
