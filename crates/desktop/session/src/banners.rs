//! The banner stack's data: the live banners the session shows and what the person did with one.
//! A surface paints a copy; the notification service's log is where they live.

use tilo_notifications_service::centre::{DesktopNotifications, Notification};

/// The margin a panel pinned to a display's top-right corner keeps from its edge: one number for
/// the banner stack, the notification centre and quick settings, so the corner reads as one place
/// rather than three panels that nearly line up. The overlay stack that hangs the centre and
/// quick settings under the bar reads this constant too.
pub const CORNER_INSET: f64 = 8.0;

/// What a surface shows: a copy of the live banners.
#[derive(Clone, Debug, Default)]
pub struct BannerFeed {
    /// Live banners, oldest first.
    pub banners: Vec<Banner>,
}

/// One live banner and the choices it offers.
#[derive(Clone, Debug)]
pub struct Banner {
    pub notification: Notification,
    /// The choices, as `(key, label)` : the card draws at most two.
    pub actions: Vec<(String, String)>,
}

/// What the person did with a banner, for the session to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BannerAsk {
    /// The person selected banner `id` (not its close button).
    Activate(u32),
    /// The person closed banner `id` .
    Dismiss(u32),
    /// The person chose one of banner `id` 's choices.
    Invoke(u32, String),
}

/// The banners of a [`DesktopNotifications`] log, for a banner surface of the host's own.
pub trait Banners {
    /// The banners shown now. Nothing while the centre is open: a banner there would stand over
    /// the rows the person is reading.
    fn feed(&self) -> BannerFeed;
    /// Carry out what the person did on a banner surface of the host's own.
    fn answer(&self, ask: BannerAsk);
}

impl Banners for DesktopNotifications {
    fn feed(&self) -> BannerFeed {
        if self.log.centre_open.get() {
            return BannerFeed::default();
        }
        let log = self.log();
        BannerFeed {
            banners: log
                .active()
                .iter()
                .map(|notification| Banner {
                    actions: self.actions_for(notification),
                    notification: notification.clone(),
                })
                .collect(),
        }
    }

    fn answer(&self, ask: BannerAsk) {
        match ask {
            BannerAsk::Activate(id) => self.activate(id),
            BannerAsk::Dismiss(id) => self.dismiss(id),
            BannerAsk::Invoke(id, key) => self.invoke_action(id, &key),
        }
    }
}
