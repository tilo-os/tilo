//! Device-local documents served by a window's page engine. The window opens exactly one
//! item. Its root can offer actions and other views without ever selecting another item
//! from the workspace or replacing the document under a running engine.

use tilo_render_protocol::patch::{self as ui, ToApp, ToUi, Words};

use super::{Instance, Mode, Shown, wire};
use crate::meta::{returns_window_page, window_page};
use crate::runtime::store::Store as _;
use crate::runtime::{InvokeOutcome, ResourceRef, Value, ViewInstance};

pub(super) enum Resume {
    Waiting(String),
    Drawing(Box<Drawing>),
    Proposed {
        binding: Box<Binding>,
        acknowledged: bool,
    },
    Refused(&'static str),
}

/// An unanswered record read can leave either the root or the selected
/// document waiting. Keep the view and its subscriptions here until it
/// can send the complete first frame. The window still owns the engine.
pub(super) struct Drawing {
    binding: Binding,
    view: ViewInstance,
}

/// The committed address stays here for comparison while the window checks
/// its engine. Only the opaque item and the verified caller go in the marker.
#[derive(PartialEq)]
pub(super) struct Binding {
    root: ResourceRef,
    page: ResourceRef,
    address: String,
    invoker: ui::PageInvoker,
}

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

    /// The window already opened both its root and its item. Neither
    /// opening action should run again when it replaces its connection.
    pub fn resume_page(&mut self, item: String) {
        self.defer_page();
        self.opened_ran = true;
        self.page_resume = Some(Resume::Waiting(item));
    }

    /// Until the window acknowledges this binding, it owns the document and
    /// no action, including closing it, belongs to this instance.
    #[must_use]
    pub fn resuming_page(&self) -> bool {
        self.page_resume.is_some()
    }

    /// A failed handover stays unconfirmed while the host drops the connection.
    pub fn refuse_page_resume(&mut self) {
        self.page_resume = Some(Resume::Refused("the workspace connection changed"));
    }

    /// The exact page of this root, as this person can read it now. Recheck
    /// at acknowledgment in case the store moved while the window decided.
    fn retained_page(&self, item: &str) -> Result<Binding, &'static str> {
        if self.mode != Mode::Live || self.windowless {
            return Err("this instance has no live window");
        }
        let host = self.host().ok_or("no page host")?;
        let package = host.loaded(&self.app).ok_or("no page package")?;
        let (_, root_type) = package.main().ok_or("no default page root")?;
        let page = window_page(&package.meta).ok_or("no window page")?;
        let at = ResourceRef::parse_id(item, page.id.clone()).ok_or("invalid page reference")?;
        let invoker = self
            .page
            .as_ref()
            .and_then(|page| page.resume_owner(host.viewer()))
            .ok_or("no verified local window owner")?;
        if at.item.is_none()
            || at.id_string() != item
            || host.store().holds(&at).as_ref() != Some(&page.id)
        {
            return Err("no matching stored page");
        }
        if !host.runtime().readers_admit(host.viewer(), &at) {
            return Err("page reader not admitted");
        }
        if !host.reads_for(host.viewer())(&at) {
            return Err("page read not allowed");
        }
        if host.private_page_item(&at) {
            return Err("page privacy could not be verified");
        }
        if !host.runtime().allows_opening(host.viewer(), &at) {
            return Err("page opening not allowed");
        }
        let (root, field) = host
            .store()
            .container(&at)
            .ok()
            .flatten()
            .ok_or("no page container")?;
        let collection = package
            .meta
            .type_named(&root.ty)
            .ok_or("no declared root type")?
            .fields
            .iter()
            .find(|entry| entry.id == field)
            .ok_or("no declared page collection")?;
        if root.ty != root_type
            || root.item.is_some()
            || root.doc != at.doc
            || !host.reads_for(host.viewer())(&root)
            || !package.meta.document_items.iter().any(|items| {
                items.ty == page.id
                    && items.field == collection.name
                    && package
                        .meta
                        .named_roots
                        .iter()
                        .filter(|named| named.ty == root.ty)
                        .any(|named| named.name == items.root)
            })
        {
            return Err("page root does not match the package");
        }
        // Browser limits continuation to ordinary windows recording visits.
        // An unreadable profile cannot establish an ordinary page.
        if self.app == tilo_app_id::apps::BROWSER
            && (!matches!(host.runtime().read(&at, "visitor"), Ok(Value::Bool(false)))
                || !matches!(host.runtime().read(&at, "paused"), Ok(Value::Bool(false)))
                || !matches!(host.runtime().read(&at, "account"), Ok(Value::Text(name)) if name.is_empty()))
        {
            return Err("page profile could not be verified");
        }
        let Ok(Value::Text(address)) = host.runtime().read(&at, "url") else {
            return Err("page address unavailable");
        };
        (!address.is_empty())
            .then_some(Binding {
                root,
                page: at,
                address,
                invoker,
            })
            .ok_or("no committed page address")
    }

    /// Bind the retained item to the already existing root without creating
    /// resources, running either opened hook or asking the engine anything.
    fn prepare_page(&mut self, item: &str) -> Result<Resume, &'static str> {
        let binding = self.retained_page(item)?;
        let view = self
            .host()
            .ok_or("page host ended")?
            .open_view_beside(&self.app, &self.root_view, &self.root_beside, &binding.root)
            .map_err(|_| "page root view could not open")?;
        if !view
            .show_retained(&binding.page)
            .map_err(|_| "page selection failed")?
        {
            return Err("page selection was not the window's kept item");
        }
        let view = self.spaced(ui::Level::Root, view);
        self.propose_page(Box::new(Drawing { binding, view }))
    }

    fn propose_page(&mut self, mut drawing: Box<Drawing>) -> Result<Resume, &'static str> {
        drawing
            .view
            .poll_patches()
            .map_err(|_| "page view could not update")?;
        // A loading frame cannot be acknowledged. No patches, controls
        // or effects may follow an offer until the window accepts it.
        if drawing.view.tree().first_of_kind("ui.WebView").is_none() {
            return Ok(Resume::Drawing(drawing));
        }
        let Drawing { binding, view } = *drawing;
        let mut root = Shown::new(binding.root.clone(), view);
        root.in_place = Some(binding.page.clone());
        self.page
            .as_ref()
            .ok_or("missing page station")?
            .document
            .set(binding.page.clone())
            .map_err(|_| "page station already bound")?;
        self.root = Some(root);
        self.started = true;
        self.loading = false;
        let item = binding.page.id_string();
        self.out.push(ToUi::ResumePage {
            item: item.clone(),
            invoker: binding.invoker.clone(),
        });
        self.out.push(ToUi::PageItem {
            item,
            beside: false,
        });
        self.send_open(ui::Level::Root, None);
        self.recheck_undoable();
        self.flush();
        Ok(Resume::Proposed {
            binding: Box::new(binding),
            acknowledged: false,
        })
    }

    /// Accept only the proposal the retained window acknowledged. Keep the
    /// connection provisional for the host's hangup check at the end of that
    /// turn. Input after the acknowledgment waits for the first live frame.
    pub fn advance_page_resume(&mut self, decided: bool) -> bool {
        let members = self.follow_members();
        let Some(resume) = self
            .page_resume
            .replace(Resume::Refused("page acknowledgment did not match"))
        else {
            self.page_resume = None;
            return false;
        };
        match resume {
            refused @ Resume::Refused(_) => {
                self.page_resume = Some(refused);
                false
            }
            Resume::Waiting(item) => {
                let early = self.take_arrived();
                if early.iter().any(|m| matches!(m, ToApp::PageResumed { .. })) {
                    return true;
                }
                if !decided {
                    self.page_resume = Some(Resume::Waiting(item));
                    return members || !early.is_empty();
                }
                self.page_resume = Some(self.prepare_page(&item).unwrap_or_else(Resume::Refused));
                true
            }
            Resume::Drawing(drawing) => {
                let early = self.take_arrived();
                if early.iter().any(|m| matches!(m, ToApp::PageResumed { .. })) {
                    return true;
                }
                if !decided || !drawing.view.woken() {
                    self.page_resume = Some(Resume::Drawing(drawing));
                    return members || !early.is_empty();
                }
                let item = drawing.binding.page.id_string();
                if self.retained_page(&item).as_ref() != Ok(&drawing.binding) {
                    return true;
                }
                self.page_resume = Some(self.propose_page(drawing).unwrap_or_else(Resume::Refused));
                true
            }
            Resume::Proposed {
                binding,
                acknowledged,
            } => {
                let item = binding.page.id_string();
                if self.retained_page(&item).as_ref() != Ok(binding.as_ref())
                    || self.page_document() != Some(&binding.page)
                    || self.root.as_ref().and_then(|view| view.in_place.as_ref())
                        != Some(&binding.page)
                {
                    return true;
                }
                if acknowledged {
                    self.page_resume = None;
                    return true;
                }
                let arrived = self.take_arrived();
                let changed = members || !arrived.is_empty();
                let mut messages = arrived.into_iter();
                let ack = messages.find_map(|message| match message {
                    ToApp::PageResumed { item } => Some(item),
                    _ => None,
                });
                if let Some(confirmed) = &ack {
                    if *confirmed != item
                        || messages
                            .as_slice()
                            .iter()
                            .any(|m| matches!(m, ToApp::PageResumed { .. }))
                    {
                        return true;
                    }
                    self.ahead
                        .extend(self.rich_chains.coalesced(messages.collect()));
                }
                self.page_resume = Some(Resume::Proposed {
                    binding,
                    acknowledged: ack.is_some(),
                });
                changed
            }
        }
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
