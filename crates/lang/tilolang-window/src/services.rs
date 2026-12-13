//! The services a window's apps call that run outside them, run in the window's own process: a
//! provider the session runs for a person (their settings sections), keeping what it holds in
//! memory. A window with one changes what the provider keeps as a live window does, by the
//! provider's own actions, and reads it back as the provider's readings: a scenario that makes a
//! person's themes makes them through the appearance's own `import-theme`, and the view reads
//! the themes the provider then publishes.
//!
//! Each call is built as the window's host builds it for the device's dispatch
//! ([`tilolang_tilo::call::Callees`]), and admitted as the device admits it: an app that changes
//! what a provider keeps holds the grant the provider asks for ([`Service::grant`]), declared in
//! its package, or the call is refused and says which grant it lacks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Value as Json};
use tilolang_tilo::call::Callees;
use tilolang_tilo::host::Host;
use tilolang_tilo::runtime::ResourceRef;
use tilolang_tilo::runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_tilo::task::Answered;

/// A provider a window runs beside its app, as the session runs it for the person.
pub trait Service {
    /// The app it publishes its resources and actions as (`so.tilo.settings.sections`).
    fn app(&self) -> &'static str;

    /// The capability an app's package asks for to change what it keeps (`settings.system`), as
    /// the device grants it; `None` when any app that uses it may.
    fn grant(&self) -> Option<&'static str>;

    /// The reading of `resource` now, as its state's JSON; `None` for one it does not publish.
    fn read(&self, resource: &str) -> Option<Json>;

    /// Carry out `action` of its resource `resource` with `arguments`, as its action API takes
    /// them.
    ///
    /// # Errors
    /// Why it refused or did not do it, as the person is told.
    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Json>,
    ) -> Result<(), String>;
}

/// Makes a fresh provider for each window: what one window changes no other window sees.
pub type MakeService = fn() -> Box<dyn Service>;

/// The providers a window of `app` runs, and the resources their calls changed that the window
/// has not yet read back.
pub(crate) struct Served {
    app: String,
    grants: Vec<String>,
    services: Vec<Box<dyn Service>>,
    callees: Callees,
    moved: Vec<(usize, ResourceRef)>,
}

impl Served {
    /// The providers `made` makes, for a window of `app`, whose package asks for `grants`. `None`
    /// when the app uses none of them: its window calls nothing that runs here.
    pub(crate) fn new(
        app: &str,
        uses: &[String],
        grants: &[String],
        made: &[MakeService],
    ) -> Result<Option<Self>, String> {
        let services: Vec<Box<dyn Service>> = made
            .iter()
            .map(|make| make())
            .filter(|service| uses.iter().any(|used| used == service.app()))
            .collect();
        // A window of an app that uses a platform package carries what the app calls of it even
        // where the window runs no provider for it: the platform's app is absent here, and its
        // call is the press's to make, as a real session makes it. Only an app that uses none
        // takes no invoker, and calls nothing beside its own records.
        if uses.is_empty() {
            return Ok(None);
        }
        let mut apps = HashMap::new();
        for service in &services {
            let meta = tilolang_tilo::platform::platform_package(service.app())?;
            apps.insert(meta.app.clone(), meta);
        }
        let callees = Callees {
            published: apps.keys().cloned().collect(),
            apps,
            addresses: tilolang_tilo::platform::session_addresses()?,
            ..Callees::default()
        };
        Ok(Some(Self {
            app: app.to_owned(),
            grants: grants.to_vec(),
            services,
            callees,
            moved: Vec::new(),
        }))
    }

    /// Run `invocation` at the provider that publishes its app, as the device's dispatch runs it
    /// there.
    fn invoke(&mut self, invocation: &Invocation) -> Invoked {
        let app = invocation.app();
        let Some(at) = self
            .services
            .iter()
            .position(|service| service.app() == app)
        else {
            // The platform's app the call names runs here as its absence does: the window has no
            // reading of it to change, and the press that made the call carries. An app of the
            // workspace that runs nowhere beside the window is refused, as a host with no
            // dispatch refuses it.
            if let Ok(pkg) = tilolang_tilo::platform::platform_package(app) {
                let name = invocation.name();
                let norm = name.replace('_', "-");
                let returns_value = pkg
                    .actions
                    .iter()
                    .find(|a| {
                        a.name == name
                            || a.id == name
                            || a.verb == name
                            || a.name.replace('_', "-") == norm
                            || a.verb.replace('_', "-") == norm
                    })
                    .and_then(|a| a.result.as_deref())
                    .is_some_and(|r| !r.is_empty() && r != "Unit");
                if returns_value {
                    return Invoked::Pending(format!("web:{app}:{name}"));
                }
                return Invoked::Done(tilolang_tilo::runtime::Value::Unit);
            }
            return Invoked::Refused(format!(
                "`{}` is an action of {app}, which runs nowhere beside this window",
                invocation.name()
            ));
        };
        if let Some(grant) = self.services.get(at).and_then(|service| service.grant())
            && !self.grants.iter().any(|held| held == grant)
        {
            return Invoked::Refused(format!(
                "{} may not change what {app} keeps: its package does not ask for `{grant}`, \
                 the grant `{}` needs",
                self.app,
                invocation.name()
            ));
        }
        let call = match self.callees.call(invocation) {
            Ok(call) => call,
            Err(Answered::Refused(why)) => return Invoked::Refused(why),
            Err(Answered::Failed(why)) => return Invoked::Failed(why),
            Err(Answered::Done(output)) => {
                return Invoked::Failed(format!("{app} answered before it was called: {output}"));
            }
        };
        let (Some(resource), Some(action)) = (
            call.get("resource").and_then(Json::as_str),
            call.get("action").and_then(Json::as_str),
        ) else {
            return Invoked::Failed(format!("{app}'s call names no resource and action: {call}"));
        };
        let arguments = call
            .get("arguments")
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        let Some(service) = self.services.get_mut(at) else {
            return Invoked::Failed(format!("{app} stopped"));
        };
        if let Err(why) = service.invoke(resource, action, &arguments) {
            return Invoked::Failed(why);
        }
        match reading_target(resource) {
            Some(target) => self.moved.push((at, target)),
            None => return Invoked::Failed(format!("`{resource}` is no resource a view reads")),
        }
        Invoked::Done(tilolang_tilo::runtime::Value::Unit)
    }

    /// Hand `host` the readings of what the calls since the last time changed: each view that
    /// reads one runs again with what the provider publishes now.
    fn take_in(&mut self, host: &Host) -> Result<(), String> {
        for (at, target) in std::mem::take(&mut self.moved) {
            let id = target.id_string();
            let reading = self
                .services
                .get(at)
                .and_then(|service| service.read(&id))
                .ok_or_else(|| format!("`{id}` reads nothing after it changed"))?;
            host.runtime()
                .set_reading(&target, &reading.to_string())
                .map_err(|error| format!("`{id}` reads nothing: {error}"))?;
        }
        Ok(())
    }
}

/// The resource a view reads as the one a provider publishes at `resource`, by the type the
/// platform names it as.
pub(crate) fn reading_target(resource: &str) -> Option<ResourceRef> {
    tilolang_tilo::platform::platform_roots()
        .into_iter()
        .find(|(published, _)| published == resource)
        .and_then(|(published, ty)| ResourceRef::parse_id(&published, ty))
}

/// The window's providers, shared by the runtime's invoker and the window that reads back what
/// they changed.
#[derive(Clone)]
pub(crate) struct Providers(Rc<RefCell<Served>>);

impl Providers {
    pub(crate) fn new(served: Served) -> Self {
        Self(Rc::new(RefCell::new(served)))
    }

    /// [`Served::take_in`].
    pub(crate) fn take_in(&self, host: &Host) -> Result<(), String> {
        self.0.borrow_mut().take_in(host)
    }
}

impl Invoker for Providers {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        self.0.borrow_mut().invoke(invocation)
    }
}
