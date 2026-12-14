//! The actions a component contributes to the record field it is bound to: a document editor's
//! find and replace, answered by the app's own process where the document is.
//!
//! `find`, `replace` and `replace_all` act on the document: find answers its matches and shows
//! them in the window that asked, and a replacement is one change of the document, undone in one
//! step. `find_step` and `find_close` act on that window's view: which match it stands on, and
//! whether its find is open, which another window of the same document does not share.
//!
//! The window's find is kept where every window's shown state is kept — the person's own record,
//! under `<resource>@<window>` — so the shell reads it with `state_shown` and the editor paints
//! it, and neither keeps a search of its own.

use serde_json::{Value as Json, json};
use tilo_actions::ActionOutput;
use tilo_render_protocol::patch::Level;
use tilolang_runtime::meta::FieldKind;
use tilolang_runtime::store::{ChangeNote, FieldSpec, FieldValue, Mutation, Store as _};
use tilolang_runtime::value::ResourceRef;
use tilolang_runtime::view_state::shown_window;
use tilolang_tilo::personal::Keep;

use tilolang_runtime::ids::Actor;

use super::{Hosted, Refused};

/// The state a window keeps of its find, as its bar reads it and its editor paints it.
const FIND: &str = "find";

/// A list find a window asked for whose lists the app has not narrowed yet: the next frame counts
/// what it left of what it listed, and keeps it for the window.
pub(super) struct PendingListFind {
    /// The person the window's find belongs to.
    person: String,
    /// The document the window shows, as published.
    resource: String,
    /// The window that asked.
    window: String,
    /// The words it was asked with.
    query: String,
    /// How they were matched.
    options: tilo_doc::find::FindOptions,
}

/// The actions a component can contribute that this process answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Find,
    Step,
    Close,
    Replace,
    ReplaceAll,
}

/// What a contributed action's payload names: the verb, the field it acts on and the document.
struct Ask {
    verb: Verb,
    resource: String,
    type_name: String,
    field: String,
    arguments: Json,
}

impl Hosted {
    /// A window's device-local page owns its find. Its query and even its address
    /// stay out of the personal view state that follows the person between devices.
    fn page_find(&self) -> bool {
        tilolang_tilo::meta::window_page(&self.bundle.meta).is_some()
    }

    /// Put an empty find for each document this window shows in the person's record, so its bar
    /// draws the find — its field, its count of none — before the person typed in it. Each
    /// document once, and never over a find the window kept already.
    pub(super) fn seed_find(&mut self) {
        if self.spec.shows != runtime_portal::process_link::Shows::View || self.page_find() {
            return;
        }
        let person = self.spec.person.clone();
        for target in self.instance.shown_targets() {
            let Some(declared) = self
                .bundle
                .meta
                .types
                .iter()
                .find(|known| known.id == target.ty)
            else {
                continue;
            };
            // The find the record's own view offers: a document's matches, or the list its app
            // narrows in place.
            let Some(made) = self
                .bundle
                .meta
                .views
                .iter()
                .flat_map(|view| view.contributed.iter())
                .find(|made| {
                    made.ty == declared.name
                        && made.actions.iter().any(|action| action.name == "find")
                })
            else {
                continue;
            };
            // A component bound to a field finds in that document; one that frames the window
            // finds in the list its app shows.
            let (acts_on, replaces) = if made.field.is_empty() {
                (self.lists_acts_on(), false)
            } else {
                ("document".to_owned(), true)
            };
            let resource = tilolang_tilo::naming::resource_id(&self.spec.app, &target.id_string());
            if !self.find_seeded.insert(resource.clone()) {
                continue;
            }
            let address = addressed(&resource, &self.spec.instance.to_string());
            if tilolang_tilo::personal::shown_json(
                &*self.store.port(),
                &self.spec.app,
                &person,
                &address,
                FIND,
            )
            .ok()
            .flatten()
            .is_some()
            {
                continue;
            }
            let state = tilo_doc::find::FindState {
                acts_on,
                replaces,
                total: if made.field.is_empty() {
                    self.list_rows()
                } else {
                    0
                },
                ..tilo_doc::find::FindState::default()
            };
            let keep = Keep::View {
                person: person.clone(),
                window: shown_window(&address),
                state: FIND.to_owned(),
                value: serde_json::to_value(&state).unwrap_or_default(),
            };
            let _ = tilolang_tilo::personal::keep(
                &*self.store.port(),
                &self.spec.app,
                &person,
                &[keep],
            );
        }
    }

    /// Answer the contributed action `payload`, as the app's own process: what a document
    /// editor's find, its step and close, and its replacement are.
    pub(super) fn run_contributed(
        &mut self,
        payload: &[u8],
        actor: &tilolang_runtime::ids::Actor,
    ) -> Result<ActionOutput, Refused> {
        let ask = Self::read_ask(payload)?;
        match ask.verb {
            Verb::Find => self.find_action(&ask, actor),
            Verb::Step => self.find_step(&ask, actor),
            Verb::Close => self.find_close(&ask, actor),
            Verb::Replace => self.replace_action(&ask, actor, false),
            Verb::ReplaceAll => self.replace_action(&ask, actor, true),
        }
    }

    /// What a window's find acts on where the component frames a list: `list` while the window
    /// lists rows its app narrows, else `query` where the app searches itself (a page).
    fn lists_acts_on(&self) -> String {
        if self.list_rows() > 0 || !self.list_lengths().is_empty() {
            "list".to_owned()
        } else {
            "query".to_owned()
        }
    }

    /// How many rows the window's first list holds now.
    fn list_rows(&self) -> usize {
        self.list_lengths().first().copied().unwrap_or(0)
    }

    /// Every list the window shows, the first first: what its search narrows and counts.
    fn list_lengths(&self) -> Vec<usize> {
        let root = self.instance.list_lengths(Level::Root);
        if root.is_empty() {
            self.instance.list_lengths(Level::Detail)
        } else {
            root
        }
    }

    /// `find` where the component frames a list: the app narrows what it lists in place, and the
    /// window keeps how many rows are left of how many it listed. The count follows on the frame
    /// the app answered in.
    fn find_list(&mut self, ask: &Ask, actor: &Actor) -> Result<ActionOutput, Refused> {
        let window = self.require_window(ask, "narrow the list it shows")?;
        let person = person_of(actor)
            .ok_or_else(|| {
                Refused::new(
                    "permission_denied",
                    "a window's find is the person's own, and this caller is none",
                )
            })?
            .to_owned();
        let query = ask
            .arguments
            .get("query")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned();
        let options = options_of(&ask.arguments)?;
        let address = addressed(&ask.resource, &window);
        // What the list held before anything was typed: what the narrowing counts of.
        let total = if query.is_empty() {
            self.list_totals.remove(&address);
            0
        } else if let Some(total) = self.list_totals.get(&address) {
            *total
        } else {
            let total = self.list_rows();
            self.list_totals.insert(address.clone(), total);
            total
        };
        // The app's own search, on the frame it declares: what the window's bar asked, here.
        self.instance.fire_search(&query);
        let acts_on = self.lists_acts_on();
        // What the narrowed list shows now, of what it listed before anything was typed.
        let shown = self.list_rows();
        let state = tilo_doc::find::FindState {
            query: query.clone(),
            options,
            acts_on,
            current: shown,
            total,
            replaces: false,
            regex: false,
            hex: false,
            matches: Vec::new(),
        };
        if self.page_find() {
            // The page heard the query above, and answers the caller directly. The
            // shell gets its running find from the current window's search driver.
            return Ok(answer(&state));
        }
        self.keep_find_as(&person, &ask.resource, &window, &state)?;
        self.pending_list_find = Some(PendingListFind {
            person,
            resource: ask.resource.clone(),
            window,
            query,
            options,
        });
        Ok(answer(&state))
    }

    /// The app answered the list find of the last frame: count what its lists show now, and keep
    /// it for the window that asked.
    pub(super) fn settle_list_find(&mut self) {
        let Some(pending) = self.pending_list_find.take() else {
            return;
        };
        let address = addressed(&pending.resource, &pending.window);
        let shown = self.list_rows();
        let total = self.list_totals.get(&address).copied().unwrap_or(shown);
        let acts_on = self.lists_acts_on();
        let state = tilo_doc::find::FindState {
            query: pending.query,
            options: pending.options,
            acts_on,
            current: shown,
            total,
            replaces: false,
            regex: false,
            hex: false,
            matches: Vec::new(),
        };
        let _ = self.keep_find_as(&pending.person, &pending.resource, &pending.window, &state);
    }

    fn read_ask(payload: &[u8]) -> Result<Ask, Refused> {
        let payload: Json = serde_json::from_slice(payload).map_err(|error| {
            Refused::new(
                "action_invalid_arguments",
                format!("the action's payload does not read: {error}"),
            )
        })?;
        let verb = match payload.get("verb").and_then(Json::as_str) {
            Some("find") => Verb::Find,
            Some("find_step") => Verb::Step,
            Some("find_close") => Verb::Close,
            Some("replace") => Verb::Replace,
            Some("replace_all") => Verb::ReplaceAll,
            Some(other) => {
                return Err(Refused::new(
                    "action_unavailable",
                    format!("this app answers no contributed action `{other}`"),
                ));
            }
            None => {
                return Err(Refused::new(
                    "action_invalid_arguments",
                    "the action names no verb",
                ));
            }
        };
        let text = |name: &str| {
            payload
                .get(name)
                .and_then(Json::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    Refused::new(
                        "action_invalid_arguments",
                        format!("the contributed action names no `{name}`"),
                    )
                })
        };
        Ok(Ask {
            verb,
            resource: text("resource")?,
            type_name: text("type")?,
            field: text("field")?,
            arguments: payload
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| Json::Object(serde_json::Map::new())),
        })
    }

    /// The document the ask names: its reference, the field's id and kind, and what it holds.
    fn document(&self, ask: &Ask) -> Result<(ResourceRef, FieldKind, Doc), Refused> {
        let meta = &self.bundle.meta;
        if ask.resource.is_empty() {
            return Err(Refused::new(
                "action_invalid_arguments",
                "the action names no document",
            ));
        }
        let declared = meta.type_named(&ask.type_name).ok_or_else(|| {
            Refused::new(
                "action_unavailable",
                format!("this app declares no type `{}`", ask.type_name),
            )
        })?;
        let field = declared
            .fields
            .iter()
            .find(|known| known.id == ask.field || known.name == ask.field)
            .ok_or_else(|| {
                Refused::new(
                    "action_unavailable",
                    format!(
                        "this app's `{}` has no field `{}`; its fields are: {}",
                        declared.name,
                        ask.field,
                        declared
                            .fields
                            .iter()
                            .map(|known| known.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            })?;
        let at = ResourceRef::parse_id(&ask.resource, declared.id.clone()).ok_or_else(|| {
            Refused::new(
                "action_invalid_arguments",
                format!("`{}` is not a resource of this app", ask.resource),
            )
        })?;
        let kind = self
            .store
            .kinds()
            .get(&declared.id)
            .and_then(|entry| entry.fields.get(&field.id))
            .map(|entry| entry.kind)
            .ok_or_else(|| {
                Refused::new(
                    "action_unavailable",
                    format!(
                        "this app's `{}` has no field `{}`",
                        declared.name, field.name
                    ),
                )
            })?;
        let read = self
            .store
            .read(
                &at,
                &FieldSpec {
                    id: field.id.clone(),
                    kind,
                },
            )
            .map_err(|error| Refused::new("action_failed", error.to_string()))?;
        let doc = match read {
            FieldValue::Rich(rich) => Doc::Rich(rich),
            FieldValue::Text(text) => Doc::Text(text),
            _ => {
                return Err(Refused::new(
                    "action_unavailable",
                    "find changes a document's text, and this field holds none",
                ));
            }
        };
        Ok((at, kind, doc))
    }

    /// `find`: its matches, their count and the first of them current, kept in the window that
    /// asked so its editor paints them. It answers with or without a window.
    fn find_action(&mut self, ask: &Ask, actor: &Actor) -> Result<ActionOutput, Refused> {
        if ask.field.is_empty() {
            return self.find_list(ask, actor);
        }
        let (at, _kind, doc) = self.document(ask)?;
        let query = ask
            .arguments
            .get("query")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned();
        let options = options_of(&ask.arguments)?;
        let matches = doc.matches(&query, options);
        let state = tilo_doc::find::FindState {
            query,
            options,
            acts_on: "document".to_owned(),
            current: usize::from(!matches.is_empty()),
            total: matches.len(),
            replaces: Doc::replaces(),
            regex: false,
            hex: false,
            matches,
        };
        let window = self.window(ask);
        if let Some(window) = &window {
            self.keep_find(&ask.resource, window, actor, &state)?;
            self.paint_find(&at, &ask.field, window, &state);
        }
        Ok(answer(&state))
    }

    /// `find_step`: the window's next match, or the one before. Refused where no window keeps one
    /// to step.
    fn find_step(&mut self, ask: &Ask, actor: &Actor) -> Result<ActionOutput, Refused> {
        if ask.field.is_empty() {
            return Err(Refused::new(
                "action_unavailable",
                "a list narrows as you type and has no match to step: enter searches the app",
            ));
        }
        let window = self.require_window(ask, "step to the next match")?;
        let mut state = self
            .held_find(&ask.resource, &window, actor)?
            .ok_or_else(|| Self::no_find(&window))?;
        let forward = ask
            .arguments
            .get("forward")
            .and_then(Json::as_bool)
            .unwrap_or(true);
        if state.total > 0 {
            let at = state.current.saturating_sub(1);
            let next = if forward {
                at.saturating_add(1)
            } else {
                at.saturating_add(state.total).saturating_sub(1)
            };
            let next = next.checked_rem(state.total).unwrap_or_default();
            state.current = next.saturating_add(1);
        }
        self.keep_find(&ask.resource, &window, actor, &state)?;
        let (at, _kind, _doc) = self.document(ask)?;
        self.paint_find(&at, &ask.field, &window, &state);
        Ok(answer(&state))
    }

    /// `find_close`: clear the window's matches and the marks its editor paints. Refused where no
    /// window keeps a find.
    fn find_close(&mut self, ask: &Ask, actor: &Actor) -> Result<ActionOutput, Refused> {
        if ask.field.is_empty() {
            let window = self.require_window(ask, "close its find")?;
            let person = person_of(actor)
                .ok_or_else(|| {
                    Refused::new(
                        "permission_denied",
                        "a window's find is the person's own, and this caller is none",
                    )
                })?
                .to_owned();
            // The app shows everything it lists again, as it did before the search.
            self.instance.fire_search("");
            self.list_totals.remove(&addressed(&ask.resource, &window));
            self.pending_list_find = None;
            self.keep_find_as(
                &person,
                &ask.resource,
                &window,
                &tilo_doc::find::FindState::default(),
            )?;
            return Ok(answer(&tilo_doc::find::FindState::default()));
        }
        let window = self.require_window(ask, "close its find")?;
        let state = if self.held_find(&ask.resource, &window, actor)?.is_some() {
            tilo_doc::find::FindState::default()
        } else {
            return Err(Self::no_find(&window));
        };
        self.keep_find(&ask.resource, &window, actor, &state)?;
        let (at, _kind, _doc) = self.document(ask)?;
        self.paint_find(&at, &ask.field, &window, &state);
        Ok(answer(&state))
    }

    /// `replace` and `replace_all`: the words the window stands on, or every match, take `with`,
    /// written as one change of the document.
    fn replace_action(
        &mut self,
        ask: &Ask,
        actor: &Actor,
        all: bool,
    ) -> Result<ActionOutput, Refused> {
        if ask.field.is_empty() {
            return Err(Refused::new(
                "action_unavailable",
                "a list has nothing for a replacement to change: its app searches it as it is",
            ));
        }
        let with = ask
            .arguments
            .get("with")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned();
        if with.chars().any(|c| c.is_control() && c != '\t') {
            return Err(Refused::new(
                "action_invalid_arguments",
                "the replacement holds a control character",
            ));
        }
        let window = self.window(ask);
        let state = match &window {
            Some(window) => self.held_find(&ask.resource, window, actor)?,
            None => None,
        };
        let (at, kind, doc) = self.document(ask)?;
        let (query, options, current) = match &state {
            Some(state) => (state.query.clone(), state.options, state.current),
            None => {
                return Err(Refused::new(
                    "action_unavailable",
                    "nothing is found in this document yet: find the words to replace first",
                ));
            }
        };
        let matches = doc.matches(&query, options);
        let chosen: Vec<(usize, usize, usize)> = if all {
            matches
                .iter()
                .map(|found| (found.block, found.start, found.end))
                .collect()
        } else {
            matches
                .get(current.saturating_sub(1))
                .map(|found| vec![(found.block, found.start, found.end)])
                .unwrap_or_default()
        };
        if chosen.is_empty() {
            return Err(Refused::new(
                "action_unavailable",
                "the find matches nothing to replace",
            ));
        }
        let made = doc.replaced(&chosen, &with);
        self.write_document(&at, kind, &made, ask, window.as_deref(), actor)?;
        let (_, _, now) = self.document(ask)?;
        let matches = now.matches(&query, options);
        let state = tilo_doc::find::FindState {
            query,
            options,
            acts_on: "document".to_owned(),
            current: if matches.is_empty() {
                0
            } else {
                current.min(matches.len()).max(1)
            },
            total: matches.len(),
            replaces: Doc::replaces(),
            regex: false,
            hex: false,
            matches,
        };
        if let Some(window) = &window {
            self.keep_find(&ask.resource, window, actor, &state)?;
            self.paint_find(&at, &ask.field, window, &state);
        }
        Ok(answer(&state))
    }

    /// Write `made` as one change of the document the ask names, undone in one step.
    fn write_document(
        &mut self,
        at: &ResourceRef,
        kind: FieldKind,
        made: &Doc,
        ask: &Ask,
        window: Option<&str>,
        actor: &Actor,
    ) -> Result<(), Refused> {
        let declared =
            self.bundle.meta.type_named(&ask.type_name).ok_or_else(|| {
                Refused::new("action_unavailable", "this app declares no such type")
            })?;
        let field = declared
            .fields
            .iter()
            .find(|known| known.id == ask.field || known.name == ask.field)
            .ok_or_else(|| Refused::new("action_unavailable", "this app has no such field"))?;
        let mutation = match (made, kind) {
            (Doc::Rich(rich), FieldKind::RichText) => Mutation::SetRich {
                field: field.id.clone(),
                value: rich.clone(),
            },
            (Doc::Text(text), FieldKind::Text) => Mutation::SetText {
                field: field.id.clone(),
                text: text.clone(),
            },
            _ => {
                return Err(Refused::new(
                    "action_unavailable",
                    "this field is no text to replace in",
                ));
            }
        };
        let mut store = self.store.clone();
        let txn = store
            .begin()
            .map_err(|error| Refused::new("action_failed", error.to_string()))?;
        if let Err(error) = store.apply(txn, at, &mutation) {
            store.rollback(txn);
            return Err(Refused::new("action_failed", error.to_string()));
        }
        let verb = match ask.verb {
            Verb::ReplaceAll => "replace_all",
            _ => "replace",
        };
        let args = json!({
            "field": field.name,
            "block": window.map(|window| format!("{}@{window}", ask.resource)),
        });
        store
            .commit(
                txn,
                &ChangeNote {
                    action: verb.to_owned(),
                    args,
                    invoker: Some(actor.clone()),
                    module: self.bundle.meta.module_hash.clone(),
                    ..ChangeNote::default()
                },
            )
            .map_err(|error| Refused::new("action_failed", error.to_string()))?;
        self.store = store;
        Ok(())
    }

    /// The window the ask names, or the one this instance shows.
    fn window(&self, ask: &Ask) -> Option<String> {
        ask.arguments
            .get("window")
            .and_then(Json::as_str)
            .filter(|window| !window.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                (self.spec.shows == runtime_portal::process_link::Shows::View)
                    .then(|| self.spec.instance.to_string())
            })
    }

    /// The window the ask names, refused with a reason a person reads where there is none.
    fn require_window(&self, ask: &Ask, what: &str) -> Result<String, Refused> {
        match self
            .window(ask)
            .filter(|_| self.spec.shows == runtime_portal::process_link::Shows::View)
        {
            Some(window) => Ok(window),
            None => Err(Refused::new(
                "action_unavailable",
                format!("there is no window showing this document to {what}; open it in a window"),
            )),
        }
    }

    fn no_find(window: &str) -> Refused {
        Refused::new(
            "action_unavailable",
            format!("window {window} has no find open to step: find the words first"),
        )
    }

    /// What the window keeps of its find of `resource`, when it keeps one.
    fn held_find(
        &self,
        resource: &str,
        window: &str,
        actor: &Actor,
    ) -> Result<Option<tilo_doc::find::FindState>, Refused> {
        let person = person_of(actor).ok_or_else(|| {
            Refused::new(
                "permission_denied",
                "a window's find is the person's own, and this caller is none",
            )
        })?;
        if self.page_find() {
            return Ok(None);
        }
        let address = addressed(resource, window);
        let held = tilolang_tilo::personal::shown_json(
            &*self.store.port(),
            &self.spec.app,
            person,
            &address,
            FIND,
        )
        .map_err(|error| Refused::new("action_failed", error))?;
        Ok(match held {
            Some(value) => match serde_json::from_value::<tilo_doc::find::FindState>(value) {
                Ok(state) => Some(state),
                Err(error) => {
                    tracing::warn!(
                        "a find state this app wrote under its own shape does not read: {error}; \
                         the window has no find to step"
                    );
                    None
                }
            },
            None => None,
        })
    }

    /// Keep `state` as the window's find of `resource`, in the person's own record.
    fn keep_find(
        &self,
        resource: &str,
        window: &str,
        actor: &Actor,
        state: &tilo_doc::find::FindState,
    ) -> Result<(), Refused> {
        let person = person_of(actor).ok_or_else(|| {
            Refused::new(
                "permission_denied",
                "a window's find is the person's own, and this caller is none",
            )
        })?;
        self.keep_find_as(person, resource, window, state)
    }

    /// Keep `state` as the window's find of `resource`, in `person`'s own record.
    fn keep_find_as(
        &self,
        person: &str,
        resource: &str,
        window: &str,
        state: &tilo_doc::find::FindState,
    ) -> Result<(), Refused> {
        if self.page_find() {
            return Ok(());
        }
        let address = addressed(resource, window);
        let value = serde_json::to_value(state)
            .map_err(|error| Refused::new("action_failed", error.to_string()))?;
        let keep = Keep::View {
            person: person.to_owned(),
            window: shown_window(&address),
            state: FIND.to_owned(),
            value,
        };
        tilolang_tilo::personal::keep(&*self.store.port(), &self.spec.app, person, &[keep])
            .map_err(|error| Refused::new("action_failed", error))
    }

    /// Tell the editors of `field` of the document `at` in `window` what its find found.
    fn paint_find(
        &mut self,
        at: &ResourceRef,
        field: &str,
        window: &str,
        state: &tilo_doc::find::FindState,
    ) {
        if window != self.spec.instance.to_string() {
            return;
        }
        let resource = tilolang_tilo::naming::resource_id(&self.spec.app, &at.id_string());
        let value = if state.total == 0 && state.query.is_empty() {
            None
        } else {
            serde_json::to_string(state).ok()
        };
        self.instance.set_find(&resource, field, value.as_deref());
    }
}

/// What a document holds: its paragraphs, or the text a plain text field keeps.
enum Doc {
    Rich(tilolang_runtime::rich::RichValue),
    Text(String),
}

impl Doc {
    fn texts(&self) -> Vec<String> {
        match self {
            Self::Rich(rich) => rich.blocks.iter().map(|block| block.text.clone()).collect(),
            Self::Text(text) => vec![text.clone()],
        }
    }

    fn matches(
        &self,
        query: &str,
        options: tilo_doc::find::FindOptions,
    ) -> Vec<tilo_doc::find::Match> {
        let mut found = Vec::new();
        for (block, text) in self.texts().iter().enumerate() {
            for (start, end) in tilo_doc::find::ranges(text, query, options) {
                found.push(tilo_doc::find::Match {
                    block,
                    start,
                    end,
                    snippet: snippet(text, start, end),
                });
            }
        }
        found
    }

    fn replaces() -> bool {
        true
    }

    /// This document with each `(block, start, end)` replaced by `with`, the latest range of a
    /// block first so every range still stands where the find found it.
    fn replaced(&self, matches: &[(usize, usize, usize)], with: &str) -> Self {
        let mut texts = self.texts();
        let mut ranged: std::collections::BTreeMap<usize, Vec<(usize, usize)>> =
            std::collections::BTreeMap::new();
        for (block, start, end) in matches {
            ranged.entry(*block).or_default().push((*start, *end));
        }
        for (block, mut ranges) in ranged {
            let Some(text) = texts.get_mut(block) else {
                continue;
            };
            ranges.sort_by_key(|(start, _)| *start);
            for (start, end) in ranges.iter().rev() {
                if *start <= *end
                    && *end <= text.len()
                    && text.is_char_boundary(*start)
                    && text.is_char_boundary(*end)
                {
                    text.replace_range(*start..*end, with);
                }
            }
        }
        match self {
            Self::Rich(rich) => {
                let mut rich = rich.clone();
                for (block, text) in rich.blocks.iter_mut().zip(texts) {
                    block.text = text;
                }
                Self::Rich(rich)
            }
            Self::Text(_) => Self::Text(texts.into_iter().next().unwrap_or_default()),
        }
    }
}

/// The match's own words and the few that follow them, short enough to read.
fn snippet(text: &str, start: usize, _end: usize) -> String {
    const AROUND: usize = 24;
    let mut to = start.saturating_add(AROUND).min(text.len());
    while to > start && !text.is_char_boundary(to) {
        to = to.saturating_sub(1);
    }
    // A window that cuts a word keeps the words it holds whole.
    if to < text.len()
        && let Some(space) = text.get(start..to).and_then(|words| words.rfind(' '))
    {
        to = start.saturating_add(space);
    }
    text.get(start..to)
        .unwrap_or_default()
        .trim_end_matches(|c: char| !c.is_alphanumeric())
        .trim_end()
        .to_owned()
}

fn options_of(arguments: &Json) -> Result<tilo_doc::find::FindOptions, Refused> {
    let options = arguments.get("options").and_then(Json::as_str);
    let Some(options) = options.filter(|text| !text.is_empty()) else {
        return Ok(tilo_doc::find::FindOptions::default());
    };
    let parsed: Json = serde_json::from_str(options).map_err(|error| {
        Refused::new(
            "action_invalid_arguments",
            format!("the find's options do not read: {error}"),
        )
    })?;
    if parsed.get("regex").and_then(Json::as_bool) == Some(true)
        || parsed.get("hex").and_then(Json::as_bool) == Some(true)
    {
        return Err(Refused::new(
            "action_invalid_arguments",
            "this document's find matches text, not a pattern or bytes",
        ));
    }
    Ok(tilo_doc::find::FindOptions {
        case: parsed.get("case").and_then(Json::as_bool).unwrap_or(false),
        whole: parsed.get("whole").and_then(Json::as_bool).unwrap_or(false),
    })
}

fn answer(state: &tilo_doc::find::FindState) -> ActionOutput {
    ActionOutput {
        value: Some(serde_json::Value::String(
            serde_json::to_string(state).unwrap_or_default(),
        )),
        resources: Vec::new(),
    }
}

fn person_of(actor: &Actor) -> Option<&str> {
    actor.member_id()?.person_id()
}

fn addressed(resource: &str, window: &str) -> String {
    format!("{resource}@{window}")
}
