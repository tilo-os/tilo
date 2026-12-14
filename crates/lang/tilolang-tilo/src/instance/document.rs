//! Device-local documents served by a window's page engine. The window opens exactly one
//! item. Its root can offer actions and other views without ever selecting another item
//! from the workspace or replacing the document under a running engine.

use tilo_render_protocol::patch::{self as ui, ToUi, Words};

use super::{Instance, Mode, wire};
use crate::meta::{returns_window_page, window_page};
use crate::runtime::{InvokeOutcome, ResourceRef, Value};

impl Instance {
    /// The engine and the window share a single binding.
    pub(super) fn page_document(&self) -> Option<&ResourceRef> {
        self.page.as_ref()?.document.get()
    }

    /// Wait for a hosted launch to supply the document, or to start a fresh one once its
    /// device has answered. An instance with no window never starts a document of its own.
    pub fn defer_page(&mut self) {
        self.page_deferred = true;
    }

    /// Open a fresh page through the primary action of the root, or of the page that asked
    /// for another beside it. A related launch must never fall back to an unrelated profile.
    pub fn start_page(&mut self, beside: Option<&str>) {
        if self.mode != Mode::Live || self.windowless || self.page_document().is_some() {
            return;
        }
        let Some(root) = self.root.as_ref().map(|shown| shown.target.clone()) else {
            return;
        };
        let Some(host) = self.host() else {
            return;
        };
        let Some(package) = host.loaded(&self.app) else {
            return;
        };
        let meta = &package.meta;
        let Some(page) = window_page(meta) else {
            return;
        };
        if !meta.named_roots.iter().any(|named| {
            named.ty == root.ty
                && meta
                    .document_items
                    .iter()
                    .any(|items| items.root == named.name && items.ty == page.id)
        }) {
            return;
        }
        let source = match beside {
            None => root,
            Some(resource) => {
                let Some(item) = crate::publish::split_published(resource)
                    .filter(|(app, _)| *app == self.app)
                    .and_then(|(_, id)| ResourceRef::parse_id(id, page.id.clone()))
                    .filter(|at| {
                        at.doc == root.doc
                            && at.item.is_some()
                            && host.store().type_of_id(&at.id_string()).as_ref() == Some(&page.id)
                            && host.store().contains(at)
                            && host.reads_for(host.viewer())(at)
                    })
                else {
                    self.page_failed();
                    return;
                };
                item
            }
        };
        let Some(create) = meta.actions.iter().find(|action| {
            !action.scenario
                && crate::surface::is_primary(action)
                && action.params.len() == 1
                && meta
                    .target_of(&action.params)
                    .is_some_and(|ty| ty.id == source.ty)
                && returns_window_page(meta, action)
        }) else {
            self.page_failed();
            return;
        };
        let made = host.runtime().invoke_action(
            &self.me_actor(),
            (create.id.as_str(), vec![Value::resource(&source)]),
        );
        self.commit_planned();
        match made {
            Ok(InvokeOutcome::Done(Value::Ref(made))) if made.target.ty == page.id => {
                self.route_page(&made.target, Some(ui::Front::Action), 0);
            }
            _ => self.page_failed(),
        }
    }

    /// Whether this is an opening of the window's document kind. Even a failed opening
    /// is handled here so no other view can draw it with a different page's engine.
    pub(super) fn route_page(
        &mut self,
        target: &ResourceRef,
        front: Option<ui::Front>,
        press: u64,
    ) -> bool {
        if self.mode != Mode::Live || self.windowless || target.item.is_none() {
            return false;
        }
        let Some(host) = self.host() else {
            return false;
        };
        if !host.loaded(&self.app).is_some_and(|package| {
            window_page(&package.meta).is_some_and(|page| page.id == target.ty)
        }) {
            return false;
        }
        if self
            .root
            .as_ref()
            .is_none_or(|root| root.target.doc != target.doc)
            || !host.store().contains(target)
            || !host.reads_for(host.viewer())(target)
        {
            self.page_failed();
            return true;
        }
        if let Some(current) = self.page_document() {
            if current == target {
                self.close_detail();
            } else {
                self.out.push(ToUi::PageItem {
                    item: target.id_string(),
                    beside: true,
                });
            }
            return true;
        }
        // The engine must have taken its profile before any view of the page can navigate.
        if !self.run_opened(target, press) {
            self.page_failed();
            return true;
        }
        self.commit_planned();
        if !self.show_in_place(target)
            || self.root.as_ref().and_then(|root| root.in_place.as_ref()) != Some(target)
        {
            self.page_failed();
            return true;
        }
        let Some(engine) = self.page.as_ref() else {
            self.page_failed();
            return true;
        };
        engine.document.get_or_init(|| target.clone());
        self.out.push(ToUi::PageItem {
            item: target.id_string(),
            beside: false,
        });
        self.close_history();
        if let Some(front) = front {
            self.out.push(ToUi::Front {
                front,
                shows: Some((press, wire::resource(target))),
            });
        }
        true
    }

    /// An auxiliary view of this very item (its downloads, for example) is a detail
    /// of the current window. Returning to the root's or item's default view leaves that
    /// detail and keeps the engine that has been drawing the page all along.
    pub(super) fn route_page_detail(
        &mut self,
        target: &ResourceRef,
        with: Option<&str>,
        front: Option<ui::Front>,
        press: u64,
    ) -> bool {
        if let Some(current) = self.page_document()
            && let Some(view) = with
            && let Some(package) = self.host().and_then(|host| host.loaded(&self.app))
        {
            let meta = &package.meta;
            let id = meta
                .view_named(view)
                .map_or(view, |named| named.id.as_str());
            let default = meta.default_view(&target.ty) == Some(id);
            if target == current && !default {
                return false;
            }
            if default
                && self
                    .root
                    .as_ref()
                    .is_some_and(|root| root.target == *target)
            {
                self.close_detail();
                return true;
            }
        }
        self.route_page(target, front, press)
    }

    /// The item a launch was based on went away, or its page could not be opened.
    pub fn page_failed(&mut self) {
        self.notice(Words::phrase("tilolang-open-failed"), ui::NoticeKind::Error);
    }
}
