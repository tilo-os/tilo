//! The platform's roots one window reads, followed from where the session publishes them: the
//! platform packages its bundle `use`s ([`crate::platform`]) loaded into its host, each root they
//! name followed through the process's [`PublishedSource`], and the app's own preferences, which
//! the settings service keeps. The host hands their readings in
//! ([`crate::instance::Instance::set_reading`]) and answers their actions by asking the session,
//! so a view of them never holds a copy.

use crate::platform::{load, platform_packages, platform_root_defaults, prefs_address};

/// What a followed resource's watch last answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// The resource's newest reading.
    Reading(String),
    /// No service was up for it at the revision the watch read: one may be at a later one, and
    /// the watch stays on. Nothing is known of the resource, which is not the same as its having
    /// failed to read: it keeps reading what it held (its declared defaults, or the last reading
    /// it answered) until one comes.
    Pending,
    /// The session could not read it, in its own words: what a view shows as unreadable.
    Unreadable(String),
}

/// One published resource, followed: its reading each time the session publishes one.
pub trait Reading: Send {
    /// What the watch last answered, since the last call; `None` while nothing new came.
    fn latest(&self) -> Option<Seen>;
}

/// Where the platform's published resources are reached: the session's services, which a
/// process reaches over its connection.
pub trait PublishedSource: Send + Sync {
    /// Follow the reading of the published resource `resource`, waking `wake`'s owner at each
    /// new one.
    ///
    /// # Errors
    /// No session's services are reached, or the watch was refused.
    fn follow(
        &self,
        resource: &str,
        wake: tilo_rt::wake::WakeHandle,
    ) -> Result<Box<dyn Reading>, String>;

    /// Ask the published resource `resource` to run `action` with `arguments`, as the session
    /// serves it, and hand back what it said: a refusal is its words.
    ///
    /// # Errors
    /// No session's services are reached, or the change was refused or cancelled.
    fn invoke(
        &self,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String>;

    /// The reading the published resource `resource` holds now, waited for: what a program that
    /// reads it within the program it runs asks its session for. `None` where no service
    /// publishes it yet.
    ///
    /// A host with no such line refuses: a read of a section a session serves is never answered
    /// from what this host holds, whose starting values would pass for the section's own.
    ///
    /// # Errors
    /// No session's services are reached, or the session could not read it.
    fn read(&self, resource: &str) -> Result<Option<String>, String> {
        Err(format!(
            "no session's published resources reach this host: `{resource}` cannot be read here"
        ))
    }
}

static SOURCE: std::sync::OnceLock<Box<dyn PublishedSource>> = std::sync::OnceLock::new();

/// How long a followed root may answer nothing before it is said unreadable. The session starts
/// its services as it starts, so a root none of them answers by now has none here: a person sees
/// what could not be read rather than the type's defaults, which read as a device with nothing to
/// show.
const PENDING_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Read the platform's published resources through `source` from now on. Called once, by the
/// process's start; a process with none reads no platform root.
pub fn install(source: Box<dyn PublishedSource>) {
    let _ = SOURCE.set(source);
}

fn published() -> Option<&'static dyn PublishedSource> {
    SOURCE.get().map(Box::as_ref)
}

/// The reading of the published resource `resource` as the session holds it now, waited for
/// where this process asks as it goes: what a program that reads a session-served resource asks
/// for within the program it runs.
///
/// # Errors
/// No session's published resources reach this host, or the session could not read it.
pub fn read_published(resource: &str) -> Result<Option<String>, String> {
    let source = published().ok_or_else(|| {
        format!(
            "no session's published resources reach this host: `{resource}` cannot be read here"
        )
    })?;
    source.read(resource)
}

/// Whether `target` is a section of Settings' document, which only the session serves: its
/// reading is the session's alone, never a copy this host starts with.
#[must_use]
fn session_section(target: &crate::runtime::ResourceRef) -> bool {
    target.ty.split('#').next() == Some(crate::platform::SECTIONS_APP)
}

/// A workspace directory is a live list of actionable entries. Only the
/// current publisher can say that the list is empty.
fn workspace_folder(target: &crate::runtime::ResourceRef) -> bool {
    target.ty == "tilo.workspace#Folder"
        && target.item.is_none()
        && target.doc.starts_with("files/folder~")
}

/// The platform's roots one window reads: the packages its bundle `use`s, and each root followed
/// from where the session publishes it.
#[derive(Default)]
pub struct Roots {
    /// The apps among them whose package this window loaded.
    apps: std::collections::BTreeSet<String>,
    /// The roots followed, each with the resource of the app it is.
    followed: Vec<(crate::runtime::ResourceRef, Box<dyn Reading>)>,
    /// The roots a package declares, by id: followed for as long as the window runs once a view
    /// reads one. The others are read on demand — a reading keyed by a range — and only while a
    /// view shows one.
    declared: std::collections::BTreeSet<String>,
    /// The declared resources, each as the app's package publishes it: what a view reads is
    /// followed the first time it is read, and never before.
    declared_resources: Vec<crate::runtime::ResourceRef>,
    /// The roots whose reading the session refused, by id: a refusal is final until what the app
    /// declares changes, which a signed manifest does only when the app is installed again and
    /// runs as a new process. A view that reads one is told once that it cannot be read, and the
    /// window never asks for it again in this run.
    refused: std::collections::BTreeSet<String>,
    /// When each followed root first answered nothing, by id: a root that keeps answering nothing
    /// past [`PENDING_WAIT`] is said unreadable ([`Self::read`]).
    pending_since: std::collections::BTreeMap<String, tilo_clock::time::Instant>,
    /// Wakes the window when a followed root publishes a reading.
    wake: Option<tilo_rt::wake::WakeHandle>,
    /// Whether the packages and their roots were loaded from the bundle.
    loaded: bool,
    /// The app whose window this is, when it declares preferences: the only app's preferences it
    /// reads and changes.
    own_app: Option<String>,
    /// Where this app's preferences are published (`settings/apps/<app>`): the section of the
    /// settings service it reads and sets.
    prefs: Option<String>,
    /// What each of the app's preferences types declares, by id: the service publishes only what
    /// a person set, and every field they did not reads as declared.
    prefs_defaults: std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
}

/// Why the resource `id` is another app's preferences, which this app neither reads nor changes:
/// its own live at `settings/apps/{app}`. `None` for its own, and for anything else.
#[must_use]
pub fn refuse_foreign_prefs(id: &str, app: &str) -> Option<String> {
    let other = id.split('#').next().unwrap_or(id);
    let theirs = other.strip_prefix("settings/apps/")?;
    (theirs != app).then(|| {
        format!(
            "`{id}` is the preferences of {theirs}: an app reads and changes only its own, at {}",
            prefs_address(app)
        )
    })
}

/// The settings-service call a control's edit of the preference `field` to `value` is: the
/// field's setter (`set-<field>`), with the whole new value. One app's preferences are set field
/// by field, so a bound control's change is the same change Settings makes.
#[must_use]
pub fn prefs_setter(
    field: &str,
    value: &crate::runtime::Value,
) -> (String, serde_json::Map<String, serde_json::Value>) {
    let verb = format!("set-{}", field.replace('_', "-"));
    let value = crate::runtime::value::to_argument(value).unwrap_or_default();
    (
        verb,
        serde_json::Map::from_iter([("value".to_owned(), value)]),
    )
}

impl Roots {
    /// The platform packages `uses` names, loaded into `host`, and each of their roots reading as
    /// its package declared it until a view reads it. A window follows what its code reads, never
    /// every root a package publishes: what nobody reads is never asked of the session, and the
    /// reading a view does read is followed the first time it reads it.
    pub fn load(
        &mut self,
        host: &crate::host::Host,
        uses: &[String],
        wake: &tilo_rt::wake::WakeHandle,
    ) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.wake = Some(wake.clone());
        let apps = load(host.runtime(), uses);
        if published().is_none() {
            self.apps.extend(apps);
            return;
        }
        let Ok(packages) = platform_packages() else {
            return;
        };
        for meta in packages {
            if !apps.contains(&meta.app) {
                continue;
            }
            for root in &meta.named_roots {
                let Some(published) = root.published.as_deref() else {
                    continue;
                };
                // The type a view reads the root as: its app and its name, as the platform's
                // roots name it (`so.tilo.device#Sound`).
                let Some(name) = meta
                    .types
                    .iter()
                    .find(|declared| declared.id == root.ty)
                    .map(|declared| declared.name.clone())
                else {
                    continue;
                };
                let Some(target) = crate::runtime::ResourceRef::parse_id(
                    published,
                    format!("{}#{name}", meta.app),
                ) else {
                    continue;
                };
                // A root a package declares is kept once followed, but it is followed only when a
                // view of it is read ([`Self::read`]): an app that reads none of the session's
                // controls asks the session for none of them.
                self.declared.insert(target.id_string());
                self.declared_resources.push(target.clone());
                Self::seed(host, &target);
            }
        }
        self.apps.extend(apps);
    }

    /// Follow the app's own preferences, which the settings service keeps
    /// (`settings/apps/<app>`): each reads as its declared defaults until the service answers,
    /// and every view that reads one runs again when it does. An app that declares none reads
    /// nothing here.
    pub fn load_prefs(
        &mut self,
        host: &crate::host::Host,
        meta: &tilolang::meta::PackageMeta,
        wake: &tilo_rt::wake::WakeHandle,
    ) {
        if meta.prefs.is_empty() {
            return;
        }
        let address = prefs_address(&meta.app);
        self.own_app = Some(meta.app.clone());
        self.prefs = Some(address.clone());
        let runtime = host.runtime();
        for ty in &meta.prefs {
            let target = crate::runtime::ResourceRef::root(address.clone(), ty.clone());
            // What the app declared is what every device shows before a person sets it: the
            // settings service's reading replaces it as it arrives.
            let defaults = meta
                .types
                .iter()
                .find(|declared| declared.id == *ty)
                .map(|declared| {
                    let mut held = serde_json::Map::new();
                    for field in &declared.fields {
                        if let Some(default) = &field.default {
                            held.insert(field.name.clone(), default.clone());
                        }
                    }
                    held
                });
            if let Some(defaults) = defaults {
                let _ = runtime.set_reading(
                    &target,
                    &serde_json::Value::Object(defaults.clone()).to_string(),
                );
                self.prefs_defaults.insert(target.id_string(), defaults);
            }
            self.declared.insert(target.id_string());
            self.follow(&target, wake.clone());
        }
    }

    /// Follow `target`, the resource the session publishes: a listing is published by the app
    /// that answers it, under that app's own id, never under the `*` its records are named by in
    /// the runtime ([`crate::runtime::foreign::LISTING`]).
    fn follow(&mut self, target: &crate::runtime::ResourceRef, wake: tilo_rt::wake::WakeHandle) {
        let Some(source) = published() else {
            return;
        };
        let address = if crate::runtime::foreign::is_listing(target) {
            crate::platform::listing_of(&target.ty)
                .map_or_else(|| target.id_string(), |(app, _)| app.to_owned())
        } else {
            target.id_string()
        };
        match source.follow(&address, wake) {
            Ok(reading) => self.followed.push((target.clone(), reading)),
            Err(why) => {
                // Refused now: the same refusal stands for this window's whole run, so the
                // session is not asked again on every pass a view reads it.
                self.refused.insert(target.id_string());
                tracing::debug!(
                    resource = %address,
                    %why,
                    "a platform root is not read here"
                );
            }
        }
    }

    /// Start `target` reading what it would before its app publishes anything
    /// ([`platform_root_defaults`]), so a view that reads a field of it runs as the app opens,
    /// rather than trapping on a resource with no reading at all. The session's first reading
    /// replaces it. A root the host reads in its own workspace (its members) reads as it is
    /// there.
    fn seed(host: &crate::host::Host, target: &crate::runtime::ResourceRef) {
        if host.reads_in_workspace(target) {
            return;
        }
        // A seeded `{}` could pass for the person's settings or an empty folder.
        if session_section(target) || workspace_folder(target) {
            return;
        }
        // A listing lists nothing before its app publishes anything: an empty listing, never a
        // reading that holds no list, which a query of it traps on.
        let reading = if crate::runtime::foreign::is_listing(target) {
            serde_json::json!({ crate::runtime::foreign::LISTED: [] }).to_string()
        } else {
            platform_root_defaults(&target.id_string()).to_owned()
        };
        let _ = host.runtime().set_reading(target, &reading);
    }

    /// Whether `app` is a platform app this window reads: what its views change is its
    /// resources' actions, asked of the session's services.
    #[must_use]
    pub fn reads(&self, app: &str) -> bool {
        self.apps.contains(app)
    }

    /// Ask the published resource `resource` to run `action` with `arguments`, as the session
    /// serves it, and hand back what it said.
    ///
    /// # Errors
    /// No session's services are reached, or the change was refused or cancelled.
    pub fn invoke(
        &self,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        if let Some(app) = self.own_app.as_deref()
            && let Some(why) = refuse_foreign_prefs(resource, app)
        {
            return Err(why);
        }
        published()
            .ok_or_else(|| "nothing reads the platform's resources here".to_owned())?
            .invoke(resource, action, arguments)
    }

    /// Hand the runtime every new reading of the roots followed, and follow the ones its views
    /// read before they were. Whether a reading moved, which runs those views again, and only
    /// them: a reading is parsed once as it arrives, never per frame.
    #[allow(
        clippy::too_many_lines,
        reason = "drains pending reads, applies arrivals, and subscribes newly requested roots in one pass"
    )]
    pub fn read(
        &mut self,
        host: &crate::host::Host,
        reads: impl Fn(&crate::runtime::ResourceRef) -> bool,
    ) -> bool {
        let runtime = host.runtime();
        let mut moved = false;
        // An app reads only its own preferences: a view that names another app's is told so,
        // rather than left waiting for a reading no service will hand it.
        if let Some(app) = self.own_app.clone() {
            let refused: Vec<(String, String)> =
                runtime.take_wanted_if(|id, _| refuse_foreign_prefs(id, &app).is_some());
            for (id, ty) in refused {
                let Some(target) = crate::runtime::ResourceRef::parse_id(&id, ty) else {
                    continue;
                };
                let Some(why) = refuse_foreign_prefs(&id, &app) else {
                    continue;
                };
                let reading = unreadable_reading(&why);
                moved |= runtime
                    .set_reading(&target, &reading)
                    .unwrap_or_else(|error| {
                        tracing::warn!(%error, resource = %id, "a refused preference read was not said");
                        false
                    });
            }
        }
        for (target, reading) in &self.followed {
            while let Some(seen) = reading.latest() {
                match seen {
                    // Nothing is known of it yet, and that is no failure: it keeps reading what it
                    // held — its declared defaults, or the reading it last answered — and the
                    // watch wakes the views when a reading comes. A listing stays empty rather
                    // than saying it could not be read before its app has published anything.
                    // A root that keeps answering nothing is not waited on forever: past
                    // [`PENDING_WAIT`] it is said unreadable, so a view shows what could not be
                    // read instead of the defaults a device with nothing to show reads as.
                    Seen::Pending if host.reads_in_workspace(target) => {}
                    Seen::Pending => {
                        moved |= Self::unanswered(
                            &mut self.refused,
                            &mut self.pending_since,
                            target,
                            runtime,
                        );
                    }
                    Seen::Reading(_) if host.reads_in_workspace(target) => {
                        let id = target.id_string();
                        self.pending_since.remove(&id);
                        self.refused.remove(&id);
                    }
                    Seen::Reading(reading) => {
                        let id = target.id_string();
                        self.pending_since.remove(&id);
                        self.refused.remove(&id);
                        let reading = match self.prefs_defaults.get(&id) {
                            Some(defaults) => over_defaults(defaults, &reading),
                            None => reading,
                        };
                        moved |= runtime.set_reading(target, &reading).unwrap_or_else(|error| {
                            tracing::warn!(%error, resource = %target.id_string(), "a platform reading was refused");
                            false
                        });
                    }
                    Seen::Unreadable(why) => {
                        // The session refused it, or the device or the service did not answer:
                        // the resource could not be read, and asking again would not change the
                        // answer until what this app declares does.
                        self.refused.insert(target.id_string());
                        // A view reads that as it is (`unreadable(r)`) and says so, rather than
                        // reading every field as the empty value its type starts with, which
                        // reads as a device with no battery and no sound: a reading that answers
                        // replaces this one, and a refusal stands until the app runs again with
                        // a manifest that declares it.
                        let unreadable = unreadable_reading(&why);
                        moved |= runtime.set_reading(target, &unreadable).unwrap_or_else(|error| {
                            tracing::warn!(%error, resource = %target.id_string(), "a platform reading was refused");
                            false
                        });
                        tracing::debug!(resource = %target.id_string(), %why, "a platform reading could not be read");
                    }
                }
            }
        }
        // A view read a root before it was followed (a resource this bundle's platform package
        // publishes under no name it declares): it is followed now, and reads as it would start
        // until its reading comes.
        let apps = &self.apps;
        let wanted: Vec<(String, String)> = runtime.take_wanted_of(|app| apps.contains(app));
        let Some(wake) = self.wake.clone() else {
            return moved;
        };
        // A root a package declares is followed the first time one of the window's views reads
        // it: a page that shows the device's sound asks the session for it, and a page that shows
        // none of the session's controls asks for nothing.
        for target in self.declared_resources.clone() {
            let id = target.id_string();
            // The reading is kept by the type the view reads it as and its id: a root followed
            // under another type is no reading for this view.
            if self.refused.contains(&id)
                || self
                    .followed
                    .iter()
                    .any(|(held, _)| held.id_string() == id && held.ty == target.ty)
            {
                continue;
            }
            if !host.reads_in_workspace(&target) && reads(&target) {
                self.follow(&target, wake.clone());
            }
        }
        for (id, ty) in wanted {
            let Some((app, _name)) = ty.split_once('#') else {
                continue;
            };
            // The reading is kept by the type the view reads it as and its id: a root followed
            // under another type is no reading for this view.
            if !self.apps.contains(app)
                || self.refused.contains(&id)
                || self
                    .followed
                    .iter()
                    .any(|(target, _)| target.id_string() == id && target.ty == ty)
            {
                continue;
            }
            let Some(target) = crate::runtime::ResourceRef::parse_id(&id, ty.clone()) else {
                continue;
            };
            if !host.reads_in_workspace(&target) {
                self.follow(&target, wake.clone());
                Self::seed(host, &target);
            }
        }
        // A reading followed because a view read it goes once no view of this window reads it:
        // a detail beside another change, a range another window shows. The session stops
        // publishing it here, and the runtime keeps what was read of it no longer.
        let declared = self.declared.clone();
        let refused = self.refused.clone();
        self.followed.retain(|(target, _)| {
            let id = target.id_string();
            let keep = declared.contains(&id) || refused.contains(&id) || reads(target);
            if !keep && workspace_folder(target) {
                self.pending_since.remove(&id);
                runtime.forget_reading(target);
            }
            keep
        });
        moved
    }

    /// A followed root that answered nothing: most keep what they held until [`PENDING_WAIT`]
    /// passes, and is said unreadable then, so a view shows what could not be read instead of
    /// the defaults a device with nothing to show reads as. Whether that moved its reading.
    fn unanswered(
        refused: &mut std::collections::BTreeSet<String>,
        pending_since: &mut std::collections::BTreeMap<String, tilo_clock::time::Instant>,
        target: &crate::runtime::ResourceRef,
        runtime: &crate::runtime::Runtime,
    ) -> bool {
        let id = target.id_string();
        if refused.contains(&id) {
            return false;
        }
        let now = tilo_clock::now();
        match pending_since.get(&id) {
            None => {
                pending_since.insert(id, now);
                // A stale row would still offer a press. Withdraw it at once,
                // leaving the watch in place to deliver its next answer.
                if workspace_folder(target) && runtime.holds_reading(target) {
                    let unknown = unreadable_reading("the folder has no current reading");
                    return runtime
                        .set_reading(target, &unknown)
                        .unwrap_or_else(|error| {
                            tracing::warn!(%error, "a pending folder could not be withdrawn");
                            false
                        });
                }
                false
            }
            Some(since) if now.saturating_duration_since(*since) >= PENDING_WAIT => {
                pending_since.remove(&id);
                refused.insert(id.clone());
                let unreadable = unreadable_reading("the device did not answer");
                let moved = runtime.set_reading(target, &unreadable).unwrap_or_else(|error| {
                    tracing::warn!(%error, resource = %id, "a root the device did not answer was not said");
                    false
                });
                tracing::debug!(resource = %id, "a platform root was not answered");
                moved
            }
            Some(_) => false,
        }
    }
}

/// The app's preferences as the settings service publishes them (`reading`, what the person set)
/// over what the app declares (`defaults`): a field nobody set reads as declared.
fn over_defaults(defaults: &serde_json::Map<String, serde_json::Value>, reading: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(reading) {
        Ok(serde_json::Value::Object(set)) => {
            let mut held = defaults.clone();
            held.extend(set);
            serde_json::Value::Object(held).to_string()
        }
        _ => reading.to_owned(),
    }
}

/// The reading a view reads as `unreadable(r)`: what could not be read, as its reason.
fn unreadable_reading(why: &str) -> String {
    serde_json::Value::Object(serde_json::Map::from_iter([(
        tilolang_runtime::store::UNREADABLE.to_owned(),
        serde_json::Value::String(why.to_owned()),
    )]))
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::resources::ResourceStore;
    use tilolang_runtime::store::UNREADABLE;
    use tilolang_runtime::{Actor, ids::MemberId};

    /// A source whose root answers nothing: each pass it is asked, it answers nothing once, as a
    /// service that read nothing new does.
    struct Nothing(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl Reading for Nothing {
        fn latest(&self) -> Option<Seen> {
            self.0
                .swap(false, std::sync::atomic::Ordering::Relaxed)
                .then_some(Seen::Pending)
        }
    }

    #[test]
    fn a_late_session_watch_cannot_replace_the_workspaces_members() {
        let host = Host::open(
            ResourceStore::in_memory(),
            Actor::from(MemberId::person("ada")),
            None,
            || None,
        )
        .expect("a host over the in-memory store");
        let members = crate::platform::workspace_members();
        let target =
            crate::runtime::ResourceRef::parse_id(&members.id_string(), members.ty.clone())
                .expect("a published root");
        host.runtime()
            .set_reading(&members, r#"{"people":[{"name":"Ada"}]}"#)
            .expect("the workspace supplies its members");
        let since = tilo_clock::now()
            .checked_sub(PENDING_WAIT * 2)
            .expect("in the past");
        let mut roots = Roots {
            pending_since: [(target.id_string(), since)].into(),
            followed: vec![(
                target,
                Box::new(Nothing(std::sync::Arc::new(
                    std::sync::atomic::AtomicBool::new(true),
                ))),
            )],
            ..Roots::default()
        };
        assert!(!roots.read(&host, |_| true));
        let (reading, _) = host.runtime().reading(&members).expect("still readable");
        assert_eq!(reading["people"][0]["name"], "Ada");
    }

    fn folder_watch(next: Option<Seen>) -> (Host, Roots, crate::runtime::ResourceRef) {
        struct Answer(std::sync::Mutex<Option<Seen>>);
        impl Reading for Answer {
            fn latest(&self) -> Option<Seen> {
                self.0.lock().unwrap().take()
            }
        }
        let host = Host::open(
            ResourceStore::in_memory(),
            Actor::from(MemberId::person("ada")),
            None,
            || None,
        )
        .unwrap();
        let target = crate::runtime::ResourceRef::parse_id(
            "files/folder~Trip/Notes",
            "tilo.workspace#Folder",
        )
        .unwrap();
        let reading = Answer(std::sync::Mutex::new(next));
        let roots = Roots {
            followed: vec![(target.clone(), Box::new(reading))],
            wake: Some(tilo_rt::wake::WakeHandle::default()),
            ..Roots::default()
        };
        assert!(host.runtime().reading(&target).is_none());
        assert_eq!(
            host.runtime().take_wanted(),
            [(target.id_string(), target.ty.clone())]
        );
        Roots::seed(&host, &target);
        assert!(!host.runtime().holds_reading(&target));
        host.runtime()
            .set_reading(
                &target,
                r#"{"folder":"Trip/Notes","entries":[{"name":"draft.pdf"}]}"#,
            )
            .unwrap();
        (host, roots, target)
    }

    #[test]
    fn a_pending_folder_withdraws_its_previous_entries_without_refusing_the_watch() {
        let (host, mut roots, target) = folder_watch(Some(Seen::Pending));
        assert!(roots.read(&host, |_| true));
        let (held, _) = host.runtime().reading(&target).unwrap();
        assert!(held.get(UNREADABLE).is_some());
        assert!(held.get("entries").is_none());
        assert!(!roots.refused.contains(&target.id_string()));
        assert_eq!(roots.followed.len(), 1);
    }

    #[test]
    fn returning_to_a_folder_asks_for_a_current_reading() {
        let (host, mut roots, target) = folder_watch(None);
        roots.read(&host, |_| false);
        assert!(roots.followed.is_empty());
        assert!(host.runtime().reading(&target).is_none());
        assert_eq!(
            host.runtime().take_wanted(),
            [(target.id_string(), target.ty)]
        );
    }

    #[test]
    fn leaving_a_refused_folder_does_not_ask_for_it_again() {
        let (host, mut roots, target) = folder_watch(Some(Seen::Unreadable("refused".into())));
        assert!(roots.read(&host, |_| false));
        assert!(roots.refused.contains(&target.id_string()));
        assert_eq!(roots.followed.len(), 1);
        let (held, _) = host.runtime().reading(&target).unwrap();
        assert_eq!(held[UNREADABLE], "refused");
        assert!(held.get("entries").is_none());
        assert!(host.runtime().take_wanted().is_empty());
    }

    /// A root no service answers is not a wait that never ends: past the wait it is said
    /// unreadable, so a view shows what could not be read instead of the type's defaults, which
    /// read as a device with nothing to show.
    #[test]
    fn a_root_no_service_answers_is_said_unreadable_after_the_wait() {
        let host = Host::open(
            ResourceStore::in_memory(),
            Actor::from(MemberId::person("ada")),
            None,
            || None,
        )
        .expect("a host over the in-memory store");
        host.load_builtin(
            "app test.platform \"Roots\"\n\ntype Thing {\n    name: Text\n}\n\nroot thing: Thing\n\nview thing(t: Thing) {\n    text(t.name)\n}\n\ndefault view thing for Thing\n",
            "",
        )
        .expect("the app loads over the in-memory store");
        let target = crate::runtime::ResourceRef::root(
            "devices/ada/test.platform/root-thing".to_owned(),
            "test.platform#Thing".to_owned(),
        );
        let owed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut roots = Roots {
            followed: vec![(
                target.clone(),
                Box::new(Nothing(std::sync::Arc::clone(&owed))),
            )],
            ..Roots::default()
        };
        assert!(!roots.read(&host, |_| true), "nothing is said yet");

        // The wait passed with no answer: the root is said unreadable once, and not asked again.
        let since = tilo_clock::now()
            .checked_sub(PENDING_WAIT * 2)
            .expect("a moment in the past");
        roots.pending_since.insert(target.id_string(), since);
        owed.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(roots.read(&host, |_| true), "the root is said unreadable");
        assert!(roots.refused.contains(&target.id_string()));
        let (reading, _) = host
            .runtime()
            .reading(&target)
            .expect("the root holds a reading");
        assert_eq!(
            reading.get(UNREADABLE).and_then(serde_json::Value::as_str),
            Some("the device did not answer"),
            "the reading says why it could not be read: {reading}"
        );
        assert!(!roots.read(&host, |_| true), "and it is not said again");
    }

    /// A transient `Pending` that arrives after a root already delivered a `Reading` starts a
    /// fresh wait rather than reusing the initial startup timestamp and immediately marking the
    /// root unreadable.
    #[test]
    fn a_reading_resets_pending_wait_so_later_transient_pending_does_not_mark_unreadable() {
        struct Scripted(std::sync::Mutex<std::collections::VecDeque<Seen>>);
        impl Reading for Scripted {
            fn latest(&self) -> Option<Seen> {
                self.0.lock().unwrap().pop_front()
            }
        }
        struct Shared(std::sync::Arc<Scripted>);
        impl Reading for Shared {
            fn latest(&self) -> Option<Seen> {
                self.0.latest()
            }
        }

        let host = Host::open(
            ResourceStore::in_memory(),
            Actor::from(MemberId::person("ada")),
            None,
            || None,
        )
        .expect("a host over the in-memory store");
        host.load_builtin(
            "app test.platform \"Roots\"\n\ntype Thing {\n    name: Text\n}\n\nroot thing: Thing\n\nview thing(t: Thing) {\n    text(t.name)\n}\n\ndefault view thing for Thing\n",
            "",
        )
        .expect("the app loads over the in-memory store");
        let target = crate::runtime::ResourceRef::root(
            "devices/ada/test.platform/root-thing".to_owned(),
            "test.platform#Thing".to_owned(),
        );
        let queue = std::sync::Arc::new(Scripted(std::sync::Mutex::new(
            std::collections::VecDeque::from([
                Seen::Pending,
                Seen::Reading(r#"{"name":"ready"}"#.to_owned()),
            ]),
        )));
        let mut roots = Roots {
            followed: vec![(
                target.clone(),
                Box::new(Shared(std::sync::Arc::clone(&queue))),
            )],
            ..Roots::default()
        };
        assert!(roots.read(&host, |_| true), "initial reading lands");
        assert!(
            !roots.pending_since.contains_key(&target.id_string()),
            "a delivered reading clears any prior pending timestamp"
        );
        assert!(!roots.refused.contains(&target.id_string()));

        // A transient Pending much later must start a fresh wait, never mark unreadable at once.
        queue.0.lock().unwrap().push_back(Seen::Pending);
        assert!(
            !roots.read(&host, |_| true),
            "fresh pending does not mark unreadable"
        );
        assert!(!roots.refused.contains(&target.id_string()));
        let (reading, _) = host
            .runtime()
            .reading(&target)
            .expect("the root keeps its last reading");
        assert_eq!(
            reading.get("name").and_then(serde_json::Value::as_str),
            Some("ready")
        );
        assert!(reading.get(UNREADABLE).is_none());
    }
}
