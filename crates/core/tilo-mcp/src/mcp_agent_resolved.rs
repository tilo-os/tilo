//! Invoking the action a path names: resolved once per session, and invoked
//! straight away the next time the session names the same path.

use super::*;
use tilo_actions::tree::Calling;

/// The action a path named, as resolving it found it: what the session's
/// next call of the same path invokes without resolving it again.
#[derive(Clone)]
pub(crate) struct ResolvedAction {
    pub(super) app_id: String,
    /// The provider it is invoked on.
    pub(super) provider: String,
    /// The path to the resource it is published on.
    pub(super) path: String,
    pub(super) descriptor: ActionDescriptor,
    /// Whether a provider registered on this device answers it at the device's own address
    /// ([`McpServer::device_action`]): no app's record, so its change shows no app's window.
    pub(super) device_own: bool,
}

/// Paths a session keeps resolved at most: a session naming ever new paths
/// does not grow them without end.
pub(super) const RESOLVED_PATHS: usize = 256;

/// What resolving a call's path came to: the action to invoke (with the
/// arguments handed back), or the call already answered (an app started or
/// opened).
pub(super) enum Resolution {
    At(Box<ResolvedAction>, serde_json::Map<String, Value>),
    Done(Box<Done>),
}

impl<H: ActionProvider + Send + Sync + 'static> McpServer<H> {
    /// Do the action `path` names in the app that offers it.
    pub(super) async fn do_in_app(
        &self,
        path: &str,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
    ) -> Result<Done, Failure> {
        // A caller naming an invocation is following the call it made: that call is answered
        // where it is, without resolving its action again, which the app serving the target now
        // may never publish. A founding call is answered by the person's services that started
        // after it, which publish no founding.
        if let Some(id) = invocation.as_deref().map(invocation_id).transpose()?
            && self.observed(id).await?.is_some()
        {
            let value = self.settled(id, self.held_for(wait_ms)).await?;
            return Ok(Done::Launched {
                reply: outcome(&value),
                value,
                not_shown: None,
                opened_path: None,
            });
        }
        // A path this session invoked before goes straight to what it resolved
        // to: the call costs the invocation alone, however much the app holds.
        let known = self.resolved_paths.lock_recover().get(path).cloned();
        if let Some(known) = known {
            match self
                .invoke_at(&known, arguments.clone(), invocation.clone(), wait_ms)
                .await
            {
                Ok(value) => return self.invoked_at(known, value).await,
                Err(failure)
                    if failure.uncorrelated || crate::confirm::needs_the_person(&failure) =>
                {
                    return Err(failure);
                }
                // Nothing was invoked: what the path named has gone or moved since, so
                // it is resolved again, once, and the app it was in looked up again.
                Err(_) => {
                    self.resolved_paths.lock_recover().remove(path);
                    self.tree.forget_app(&known.app_id);
                }
            }
        }
        let (known, arguments) =
            match Box::pin(self.resolve_action(path, arguments, invocation.clone(), wait_ms))
                .await?
            {
                Resolution::Done(done) => return Ok(*done),
                Resolution::At(known, arguments) => (*known, arguments),
            };
        let value = self
            .invoke_at(&known, arguments, invocation, wait_ms)
            .await?;
        // The directory can outlive a page's engine. Resolve its live offer before each
        // call so a stale window can neither be reused nor lead to a second invocation.
        if !known.descriptor.contract.uses_window_page() {
            let mut kept = self.resolved_paths.lock_recover();
            if kept.len() >= RESOLVED_PATHS {
                kept.clear();
            }
            kept.insert(path.to_owned(), known.clone());
        }
        self.invoked_at(known, value).await
    }

    /// The resolution of the call `action` for the device's address `parsed` names, where a
    /// provider registered on this device publishes it (a device's own engine at
    /// `devices/<device>/migrate`, which the packages this device hands its apps to compile
    /// their calls against name too), and no app called `devices` lists it: the workspace says
    /// which provider answers there, and the call is that provider's. `None` for any other
    /// path, which the app walk resolves as it always has.
    async fn device_action(
        &self,
        parsed: &Address,
        action: &str,
        arguments: serde_json::Map<String, Value>,
    ) -> Result<Option<Resolution>, Failure> {
        if !tilo_actions::tree::is_device_resource(parsed) {
            return Ok(None);
        }
        Ok(self
            .device_address(parsed, action, arguments)
            .await?
            .map(|(known, arguments)| Resolution::At(Box::new(known), arguments)))
    }

    /// The action `action` at the device's address `parsed` names, where a provider registered
    /// on this device publishes it: the row the workspace answers for that address, with the
    /// arguments bound as its action takes them. `None` where no such provider publishes it.
    async fn device_address(
        &self,
        parsed: &Address,
        action: &str,
        arguments: serde_json::Map<String, Value>,
    ) -> Result<Option<(ResolvedAction, serde_json::Map<String, Value>)>, Failure> {
        let resource = parsed.resource();
        let page = self
            .ask(CatalogueQuery {
                target: Some(tilo_actions::ActionAddress::new(
                    resource.clone(),
                    action.to_owned(),
                )),
                // A running app's instances publish the device's resource too: the device's own
                // row is found among all of them, not only the first.
                max_results: u32::MAX,
                ..CatalogueQuery::default()
            })
            .await?;
        // A provider a device registered answers by name; an app's instance is a peer number and
        // its launchable form a token (`launch:…`): what they publish under the device is the
        // device's own, reached at the provider that registered it.
        let Some((provider, app_id, descriptor)) = page.rows.into_iter().find_map(|row| {
            let descriptor = row.action?;
            (descriptor.address.resource == resource
                && descriptor.address.action == action
                && row.provider.parse::<u64>().is_err()
                && !row.provider.contains(':'))
            .then_some((row.provider, row.app_id, descriptor))
        }) else {
            return Ok(None);
        };
        let arguments = self.bind_resource_arguments(&descriptor, arguments).await?;
        Ok(Some((
            ResolvedAction {
                app_id,
                provider,
                path: resource,
                descriptor,
                device_own: true,
            },
            arguments,
        )))
    }

    /// Invoke the action `known` names with `arguments`: the server's answer,
    /// or why nothing was invoked.
    async fn invoke_at(
        &self,
        known: &ResolvedAction,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
    ) -> Result<Value, Failure> {
        // What a caller wrote is answered as the forms the app takes: an
        // address where it picks a resource, a label where it chooses one.
        let arguments = self
            .bind_resource_arguments(&known.descriptor, arguments)
            .await?;
        self.acted_in(&known.provider, &known.app_id);
        Box::pin(self.invoke_one(OneCall {
            provider: Addressed {
                provider: known.provider.clone(),
                app_id: Some(known.app_id.clone()),
            },
            workspace: false,
            revision: None,
            resource: known.descriptor.address.resource.clone(),
            action: known.descriptor.address.action.clone(),
            arguments,
            invocation_id: invocation,
            wait_ms,
        }))
        .await
    }

    /// How the action `known` names went, answering `value`.
    async fn invoked_at(&self, known: ResolvedAction, value: Value) -> Result<Done, Failure> {
        self.show_activated(&known.descriptor, &value, (&known.provider, &known.app_id))
            .await?;
        Ok(Done::Invoked {
            value,
            path: known.path,
            descriptor: Box::new(known.descriptor),
            provider: known.provider,
            // A device's own provider is registered under its own name (`tilo.device`, which
            // signs a device in and renews its certificates), which reads as an app's: named
            // as no app's, its change opens no window ("Device — not installed") in front of
            // the person for a call that changed no record of theirs.
            app_id: if known.device_own {
                String::new()
            } else {
                known.app_id
            },
        })
    }

    /// The action `path` names, as its app publishes it now; or how the call
    /// ended when it named the app itself (started or opened it).
    async fn resolve_action(
        &self,
        path: &str,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
    ) -> Result<Resolution, Failure> {
        let answered = |done: Done| Resolution::Done(Box::new(done));
        let parsed = Address::parse(path).map_err(|why| format!("invalid_arguments: {why}"))?;
        let action = parsed.action.clone().ok_or_else(|| {
            format!(
                "invalid_arguments: name the action: {path}#<action>; tilo_ls {path} lists them"
            )
        })?;
        if let Some(resolution) = self
            .device_action(&parsed, &action, arguments.clone())
            .await?
        {
            return Ok(resolution);
        }
        if let Some(refusal) = self.undeclared_action(&parsed, &action).await {
            return Err(refusal);
        }
        // A terminal on the workspace's shell is the device's to open: the app need not be
        // installed here.
        let acting = Self::on_workspace_shell(&parsed, &action).then(|| {
            (
                tilo_app_id::apps::TERMINAL.to_owned(),
                tilo_app_id::apps::TERMINAL.to_owned(),
                true,
            )
        });
        // A path names a type the way a listing does (`tasks.Task`), so an action is found on
        // the resource a listing showed: such a segment is read by the program form first.
        let forms = self.forms_named(&parsed).await;
        let calling = self
            .tree
            .call(tilo_actions::tree::CallAsk {
                parsed: &parsed,
                action: &action,
                arguments: &arguments,
                wait_ms,
                forms: typed(forms.as_ref()),
                acting,
            })
            .await
            .map_err(|why| {
                let said = match why {
                    // A refusal the action itself carries (it is kept for the person at the
                    // app's device) is read as what it says, not as the path naming nothing.
                    tilo_actions::tree::Unresolved::Said(said) => said,
                    other => refused_as("not_found", other.to_string()),
                };
                Failure::from(said)
            })?;
        match calling {
            Calling::At(call) => Ok(Resolution::At(
                Box::new(ResolvedAction {
                    app_id: call.app_id,
                    provider: call.provider,
                    path: call.path,
                    descriptor: call.action,
                    device_own: false,
                }),
                arguments,
            )),
            Calling::Launch {
                app_id,
                provider,
                action,
                opens,
            } => {
                if opens {
                    self.acted_in(&provider, &app_id);
                    return self
                        .running(&provider, &app_id, &action)
                        .await
                        .map(answered);
                }
                self.launched((&parsed, &app_id, &action), arguments, invocation, wait_ms)
                    .await
                    .map(answered)
            }
            Calling::Unnamed { resolved, error } => {
                let asked = (arguments, invocation, wait_ms);
                Box::pin(self.unoffered(&resolved, &action, &error, asked)).await
            }
        }
    }

    /// Whether the installed app `app_id` declares `action` in the surface its package
    /// publishes: the actions its resources offer, and those that open a window. `None` when
    /// the workspace lists no surface for it here, or one that does not read.
    ///
    /// What this device and the caller's workspace answer for the app is asked first: the app
    /// installed here may be another version than the fleet's. A built-in app whose own build
    /// this device does not answer for is known by the surface the fleet compiles in.
    /// The refusal for an action no surface of an installed app declares, when the path names one:
    /// an app that is not running declares its actions in the surface its package publishes, and a
    /// name none of them has is no action of it, answered before anything starts for it.
    async fn undeclared_action(&self, parsed: &Address, action: &str) -> Option<Failure> {
        if !below_app(parsed).is_empty()
            || tilo_actions::tree::starts_app(action)
            || Self::on_workspace_shell(parsed, action)
        {
            return None;
        }
        let Ok(AppRef::Installed { app_id, .. }) = self.tree.app_ref(&app_of(parsed)).await else {
            return None;
        };
        (self.declares_action(&app_id, action).await == Some(false)).then(|| {
            let name = app_of(parsed);
            Failure {
                terminal_code: None,
                uncorrelated: false,
                message: format!(
                    "unknown_action: {name} has no action {action}; tilo_ls {name} lists them"
                ),
                host: Some(tilo_actions::remote::ActionCallError::UnknownAction),
            }
        })
    }

    async fn declares_action(&self, app_id: &str, action: &str) -> Option<bool> {
        // What every app's window publishes beside the app's own actions (`outline`, `open`,
        // `open-link`, `activate-window`) no package declares, and every app answers.
        let hosted = collab_types::app_actions::surface();
        if hosted.verbs.iter().any(|verb| {
            [&verb.id, &verb.name]
                .iter()
                .any(|said| !said.is_empty() && said.eq_ignore_ascii_case(action))
        }) {
            return Some(true);
        }
        let surface = crate::offered::installed_surface(&self.tree, app_id).await?;
        let text = String::from_utf8_lossy(&surface);
        let file = collab_types::surface::SurfaceFile::from_json(text.as_ref()).ok()?;
        Some(crate::offered::declared(&file, action).is_some())
    }
}
