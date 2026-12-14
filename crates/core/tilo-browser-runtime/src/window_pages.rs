//! The web shell's view of a shared page. The same grants, publisher keys, wire decoder,
//! patch receiver, image cache and visible items as a native window. Only those items
//! cross into the browser's canvas, never an address to fetch or a document to execute.

use serde::Serialize;
use tilo_action_policy::WorkspacePolicy;
use tilo_desktop_model::window_share::{device_salts_of, may_watch, page_window, window_shares};
use tilo_live::page::PageObject;
use tilo_paint_stream::wire::{Payload, Viewer};
use tilo_paint_stream::{BlobRef, Color, Item, ItemKey, Point, Rect, Shape};
use tilo_session_client::{PeerStatus, WorkspaceState};

/// An offer is a grant in the workspace this tab joined. The tab id travels as text
/// as it can be larger than JavaScript's largest exact integer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Grant {
    host: String,
    tab: String,
    app: String,
    sharer: String,
}

#[derive(Serialize)]
pub(crate) struct Offer {
    #[serde(flatten)]
    grant: Grant,
    // An optional name is presentation. Renaming a person cannot replace their grant.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

pub(crate) fn offers(policy: &WorkspacePolicy, session: &PeerStatus, now: u64) -> Vec<Offer> {
    // A disconnected or removed member may still have the last names and
    // permissions cached. They confer no access outside a serving workspace.
    let Some(scope) = tilo_desktop_model::WorkspaceId::parse(&policy.workspace) else {
        return Vec::new();
    };
    if session.workspace_state(scope) != Some(WorkspaceState::Serving) {
        return Vec::new();
    }
    let Some(devices) = session.workspace_devices.get(&policy.workspace) else {
        return Vec::new();
    };
    let names = session.workspace_names.get(&policy.workspace);
    let here = hex::encode(session.device);
    let Some(person) = devices.get(&here) else {
        return Vec::new();
    };
    let owners = device_salts_of(devices.keys().cloned());
    window_shares(policy, &owners)
        .into_values()
        .filter(|share| {
            share.host != here
                && page_window(&share.app_id)
                && may_watch(policy, person, &share.app_id, share.tab, now)
                && devices
                    .get(&share.host)
                    .is_some_and(|publisher| share.published_by(policy, publisher))
        })
        .map(|share| Offer {
            name: names.and_then(|people| people.get(&share.sharer)).cloned(),
            grant: Grant {
                host: share.host,
                tab: share.tab.to_string(),
                app: share.app_id,
                sharer: share.sharer,
            },
        })
        .collect()
}

/// One explicit watch. A selection change drops the whole viewer, including its
/// previous frame and images. A renewal of the same watch keeps its patch base.
pub(crate) struct Watch {
    pub workspace: String,
    pub host: [u8; 32],
    pub tab: u64,
    grant: Grant,
    viewer: Viewer,
}

impl Watch {
    pub(crate) fn select(
        workspace: &str,
        host: [u8; 32],
        tab: u64,
        offers: &[Offer],
    ) -> Option<Self> {
        let device = hex::encode(host);
        let id = tab.to_string();
        let grant = offers
            .iter()
            .map(|offer| &offer.grant)
            .find(|offer| offer.host == device && offer.tab == id)?;
        Some(Self {
            workspace: workspace.into(),
            host,
            tab,
            grant: grant.clone(),
            viewer: Viewer::new(),
        })
    }

    pub(crate) fn matches(&self, workspace: &str, host: &[u8; 32], tab: u64) -> bool {
        self.workspace == workspace && &self.host == host && self.tab == tab
    }

    pub(crate) fn admitted(&self, offers: &[Offer]) -> bool {
        offers.iter().any(|offer| offer.grant == self.grant)
    }

    /// A lost patch, including an invalid envelope, clears the canvas immediately.
    /// The next whole frame permits painting again.
    pub(crate) fn receive(&mut self, bytes: &[u8]) -> bool {
        let Ok(object) = PageObject::decode(bytes) else {
            self.viewer.lose();
            return true;
        };
        let Ok(payload) = Payload::decode(&object.payload) else {
            self.viewer.lose();
            return true;
        };
        if object.whole != matches!(payload, Payload::Key(_)) {
            self.viewer.lose();
            return true;
        }
        self.viewer.apply(payload) || self.viewer.is_lost()
    }

    pub(crate) fn image(&self, hash: &str) -> Option<std::sync::Arc<Vec<u8>>> {
        let mut key = [0; 32];
        hex::decode_to_slice(hash, &mut key).ok()?;
        self.viewer.blob(&key)
    }

    /// Project once after draining the burst, so an article with hundreds of images
    /// is painted once. The browser asks for each visible image by its digest.
    pub(crate) fn drawing(&self) -> Option<String> {
        let frame = self.viewer.frame()?;
        let mut items = Vec::new();
        frame.visible_items(|item, offset, clip, opacity| {
            if let (Some(rect), Some(mark)) = (item.rect(), Mark::from_item(item)) {
                items.push((rect.translate(offset.x, offset.y), clip, opacity, mark));
            }
        });
        serde_json::to_string(&Drawing {
            viewport: frame.viewport,
            background: frame.background,
            items,
        })
        .ok()
    }
}

#[derive(Serialize)]
struct Drawing<'a> {
    viewport: Point,
    background: Color,
    items: Vec<(Rect, Rect, f32, Mark<'a>)>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Mark<'a> {
    Fill {
        color: Color,
        radius: f32,
    },
    Border {
        colors: [Color; 4],
        widths: [f32; 4],
        radius: f32,
    },
    Text {
        text: &'a str,
        family: &'static str,
        size: f32,
        italic: bool,
        weight: u16,
        color: Color,
        align: &'static str,
    },
    Image {
        hash: String,
    },
    Vector {
        view: Rect,
        shapes: &'a [Shape],
    },
}

impl<'a> Mark<'a> {
    fn from_item(item: &'a Item) -> Option<Self> {
        Some(match item {
            Item::Layer(_)
            | Item::Image {
                blob: BlobRef::Url(_),
                ..
            } => return None,
            Item::Fill { color, radius, .. } => Self::Fill {
                color: *color,
                radius: *radius,
            },
            Item::Border {
                colors,
                widths,
                radius,
                ..
            } => Self::Border {
                colors: *colors,
                widths: *widths,
                radius: *radius,
            },
            Item::Text {
                key,
                text,
                font,
                color,
                ..
            } => Self::Text {
                text,
                // Only the standard generic family reaches canvas. A page can't
                // select any of the shell's own downloadable fonts.
                family: tilo_paint_stream::fonts::font_class(&font.family).name(),
                size: font.size,
                italic: font.italic,
                weight: font.weight,
                color: *color,
                align: if key.part & ItemKey::SLOT == 0 {
                    "line"
                } else if key.part & ItemKey::SLOT_END != 0 {
                    "end"
                } else if key.part & ItemKey::SLOT_CENTRE != 0 {
                    "center"
                } else {
                    "start"
                },
            },
            Item::Vector {
                view_box, shapes, ..
            } => Self::Vector {
                view: *view_box,
                shapes,
            },
            Item::Image {
                blob: BlobRef::Hash(hash),
                ..
            } => Self::Image {
                hash: hex::encode(hash),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        reason = "the test expects its own wire fixtures to be accepted"
    )]

    use super::*;
    use std::collections::BTreeMap;
    use tilo_action_policy::Role;
    use tilo_desktop_model::ids::{compose_id, device_salt_of_key};
    use tilo_desktop_model::window_share::window_node;
    use tilo_paint_stream::{Frame, Layer, ROOT};
    use tilo_session_client::TransportPhase;

    const WORKSPACE: &str = "6f1d2c3b-4a59-4e8d-9c7b-1a2b3c4d5e6f";
    const HOST: [u8; 32] = [0x41; 32];
    const VIEWER: [u8; 32] = [0x42; 32];
    const TAB: u64 = compose_id(device_salt_of_key(&HOST), 1);

    #[test]
    fn only_a_granted_window_on_another_admitted_device_is_offered() {
        let [owner, reader, other] = [1_u8, 2, 3].map(|seed| hex::encode([seed; 32]));
        let mut policy = WorkspacePolicy::new(WORKSPACE, &owner);
        policy.add_member(&reader, Role::Viewer);
        let node = window_node(WORKSPACE, "so.tilo.browser", TAB);
        let devices = BTreeMap::from([
            (hex::encode(HOST), owner.clone()),
            (hex::encode(VIEWER), reader.clone()),
        ]);
        let scope = tilo_desktop_model::WorkspaceId::parse(WORKSPACE).expect("scope");
        let mut session = PeerStatus::connecting(VIEWER);
        session.phase = TransportPhase::Connected;
        session.authenticated = true;
        session.workspaces.insert(scope, true);
        session.serving.insert(scope);
        session
            .workspace_devices
            .insert(WORKSPACE.into(), devices.clone());
        let before = offers(&policy, &session, 1);
        assert!(Watch::select(WORKSPACE, HOST, TAB, &before).is_none());
        policy.share_with_everyone(&node, Some(Role::Viewer), &owner);
        session.device = HOST;
        assert!(offers(&policy, &session, 1).is_empty());
        session.device = VIEWER;
        for missing in [HOST, VIEWER] {
            let mut departed = devices.clone();
            departed.remove(&hex::encode(missing));
            session.workspace_devices.insert(WORKSPACE.into(), departed);
            assert!(offers(&policy, &session, 1).is_empty());
        }
        session
            .workspace_devices
            .insert(WORKSPACE.into(), devices.clone());
        let available = offers(&policy, &session, 1);
        let watching = Watch::select(WORKSPACE, HOST, TAB, &available).expect("granted");
        session.workspace_names.insert(
            WORKSPACE.into(),
            BTreeMap::from([(owner.clone(), "Ada".into())]),
        );
        let named = offers(&policy, &session, 1);
        assert!(watching.admitted(&named));
        assert_eq!(
            named.first().and_then(|offer| offer.name.as_deref()),
            Some("Ada")
        );
        session.unlinked.insert(scope);
        assert!(!watching.admitted(&offers(&policy, &session, 1)));
        session.unlinked.remove(&scope);
        let mut removed = session.clone();
        removed.workspaces.remove(&scope);
        removed.serving.remove(&scope);
        assert!(offers(&policy, &removed, 1).is_empty());
        let mut restricted = policy.clone();
        restricted.members.insert(
            reader.clone(),
            tilo_action_policy::RoleAssignment {
                scopes: vec![tilo_action_policy::ScopedRole {
                    scope: tilo_action_policy::TreePath::workspace(WORKSPACE).app("so.tilo.notes"),
                    role: Role::Editor,
                    by: owner.clone(),
                }],
            },
        );
        assert!(offers(&restricted, &session, 1).is_empty());
        let mut read_only_presenter = devices.clone();
        read_only_presenter.insert(hex::encode(HOST), reader.clone());
        session
            .workspace_devices
            .insert(WORKSPACE.into(), read_only_presenter);
        assert!(offers(&policy, &session, 1).is_empty());
        session
            .workspace_devices
            .insert(WORKSPACE.into(), devices.clone());
        assert!(Watch::select(WORKSPACE, VIEWER, TAB, &available).is_none());
        assert!(!watching.matches("another workspace", &HOST, TAB));
        assert!(
            serde_json::to_string(&available)
                .expect("serialize")
                .contains(&format!(r#""tab":"{TAB}""#))
        );
        policy.share_with_everyone(&node, None, &owner);
        assert!(!watching.admitted(&offers(&policy, &session, 1)));
        policy.add_member(&other, Role::Editor);
        policy.share_with_everyone(&node, Some(Role::Viewer), &other);
        assert!(offers(&policy, &session, 1).is_empty());
        let mut new_publisher = devices;
        new_publisher.insert(hex::encode(HOST), other);
        session
            .workspace_devices
            .insert(WORKSPACE.into(), new_publisher);
        let replacement = offers(&policy, &session, 1);
        assert_eq!(replacement.len(), 1);
        assert!(!watching.admitted(&replacement));
    }

    fn article(seq: u64, top: f32) -> Frame {
        let viewport = Point { x: 480.0, y: 360.0 };
        let text = |node, words: &str, y| Item::Text {
            key: ItemKey { node, part: 0 },
            rect: Rect::new(15.0, y, 190.0, 22.0),
            text: words.to_owned(),
            font: tilo_paint_stream::FontSpec {
                family: "Georgia".into(),
                size: 16.0,
                weight: 400,
                italic: false,
            },
            color: Color([0, 0, 0, 255]),
        };
        let layer = Layer {
            opacity: 1.0,
            clips: true,
            size: viewport,
            scroll: Point { x: 0.0, y: top },
            items: vec![text(1, "Start", 20.0), text(2, "After the fold", 420.0)],
            ..Layer::default()
        };
        Frame {
            seq,
            viewport,
            layers: BTreeMap::from([(ROOT, layer)]),
            background: Color([255; 4]),
        }
    }

    fn carried(payload: &Payload) -> Vec<u8> {
        PageObject {
            whole: matches!(payload, Payload::Key(_)),
            sequence: 1,
            timestamp_us: 0,
            payload: payload.encode().expect("paint payload"),
        }
        .encode()
        .expect("page envelope")
    }

    #[test]
    fn the_viewer_follows_the_presenters_scroll_and_drops_a_missing_patch_base() {
        let grant = Offer {
            name: None,
            grant: Grant {
                host: hex::encode(HOST),
                tab: TAB.to_string(),
                app: "so.tilo.browser".into(),
                sharer: "owner".into(),
            },
        };
        let mut watch = Watch::select(WORKSPACE, HOST, TAB, &[grant]).expect("granted");
        let start = article(1, 0.0);
        let next = article(2, 400.0);
        let movement = carried(&Payload::Patches(vec![start.diff(&next)]));
        assert!(watch.receive(&carried(&Payload::Key(start))));
        let drawn = watch.drawing().expect("first frame");
        assert!(drawn.contains("Start") && !drawn.contains("After the fold"));
        assert!(watch.receive(&movement));
        let drawn = watch.drawing().expect("scrolled frame");
        assert!(!drawn.contains("Start") && drawn.contains("After the fold"));
        let drawing: serde_json::Value = serde_json::from_str(&drawn).expect("drawing");
        assert_eq!(
            drawing
                .pointer("/items/0/0/y")
                .and_then(serde_json::Value::as_f64),
            Some(20.0)
        );
        // A repeated patch names an old frame. No stale view remains, and only a
        // fresh whole page can restore it.
        assert!(watch.receive(&movement));
        assert!(watch.drawing().is_none());
        assert!(watch.receive(&carried(&Payload::Key(next))));
        assert!(watch.drawing().is_some());
        assert!(watch.receive(&[0, 0, 0]));
        assert!(watch.drawing().is_none());
        assert!(watch.image("not a hash").is_none());
    }
}
