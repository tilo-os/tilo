//! A person's press of an app action is a call of its own: the host that runs the instance names
//! it ([`PressCalls::begin`]) before the action runs, so what the action writes and the calls it
//! makes are that call's, and hears how it went ([`Pressed`]) once it ran. The host also tells the
//! dispatch of the call ([`PressCalls::announce`]) before the action runs, so a job its action
//! starts names a call the device already has.

use tilo_actions::remote::InvokeArgument;
use tilo_actions::remote::press_arguments::{PressArguments, PressSlot};
use tilo_actions::{ActionAddress, InvocationId};

use crate::host::Host;
use crate::runtime::{ActionRef, InvokeOutcome, RuntimeError, Value};

/// What makes each press of the person's a call: the host running the instance, which records it
/// with the dispatch and runs it here.
pub trait PressCalls {
    /// The person pressed for the app's action published at `address`, with the press of the
    /// input serial `press` (none where no press of theirs proves it): the call it is, whose
    /// writes and child calls are its own until [`Self::end`]. `None` when it runs as no call (a
    /// window with no dispatch to record it with).
    fn begin(&self, address: &ActionAddress, press: Option<u32>) -> Option<InvocationId>;
    /// Tell the dispatch the call [`Self::begin`] named, at the app's action `address` given
    /// `argument`, is the person's press: said before the action runs, so what it starts on the
    /// device names a call the device has.
    fn announce(&self, press: InvocationId, address: &ActionAddress, argument: &InvokeArgument);
    /// The press [`Self::begin`] named ran as far as it runs now.
    fn end(&self);
}

/// A press that ran as the call `invocation`: the action at `address`, given `argument`, and how
/// it came out.
#[derive(Debug)]
pub struct Pressed {
    pub invocation: InvocationId,
    pub address: ActionAddress,
    pub argument: InvokeArgument,
    pub outcome: PressOutcome,
}

/// How a pressed action came out.
#[derive(Debug)]
pub enum PressOutcome {
    /// It ran, and answered this.
    Done(Value),
    /// It waits, as the run `run`, on what `on` names: a call it made, or a job's end.
    Waits {
        run: crate::runtime::ids::RunId,
        on: crate::host::Awaits,
    },
    /// It waits for the person's yes to the call it made of itself, which runs when they answer:
    /// the call, as it went out, whose answer is the press's.
    Asked(String),
    /// It failed, for this reason.
    Failed(String),
}

impl PressOutcome {
    /// The sole resource returned by this press. A batch cannot identify one draft's receiver.
    #[must_use]
    pub fn made_resource(&self) -> Option<&crate::runtime::value::ResourceRef> {
        match self {
            Self::Done(value) => match super::made_resources(value).as_slice() {
                [only] => Some(*only),
                _ => None,
            },
            _ => None,
        }
    }

    /// What `outcome`, a pressed action's run, came to.
    pub(super) fn of(outcome: &Result<InvokeOutcome, RuntimeError>) -> Self {
        match outcome {
            Ok(InvokeOutcome::Done(value)) => Self::Done(value.clone()),
            Ok(InvokeOutcome::Waits { run, call }) => Self::Waits {
                run: run.clone(),
                on: crate::host::Awaits::Call(call.clone()),
            },
            Ok(InvokeOutcome::WaitsJob { run, job }) => Self::Waits {
                run: run.clone(),
                on: crate::host::Awaits::Job(job.clone()),
            },
            Ok(InvokeOutcome::Asked(call)) => Self::Asked(call.clone()),
            Ok(InvokeOutcome::Denied) => Self::Failed("the person did not allow it".to_owned()),
            Err(error) => Self::Failed(error.to_string()),
        }
    }
}

/// Where `app` publishes the action `aref` runs: its name, on the resource it is run on (its first
/// argument), or on the app's package when it takes none. `None` for an action no package of
/// `app`'s declares (the platform's own, or another app's): no press of the app's.
pub(super) fn address(host: &Host, app: &str, aref: &ActionRef) -> Option<ActionAddress> {
    use crate::runtime::meta::{Ty, parse_ty};
    let package = host.loaded(app)?;
    let meta = &package.meta;
    let declared = meta
        .actions
        .iter()
        .find(|action| action.id == aref.action)?;
    let name = declared.name.clone();
    // An action of a root's own type (`root workbench: Workbench`) is published on that root's
    // document, `root-<type>`, whatever form the view gave its first argument in: the record the
    // view passed and the document are one resource to the dispatch. An action on a record under
    // a root keeps the record's own address.
    let published_root = |on: &crate::runtime::value::ResourceRef| {
        let Ty::Record(key) = parse_ty(&declared.params.first()?.ty, &meta.app).ok()? else {
            return None;
        };
        if key.app != meta.app {
            return None;
        }
        let ty = meta.type_named(&key.name)?;
        if ty.origin.is_some() {
            return None;
        }
        let root = meta
            .named_roots
            .iter()
            .find(|root| root.ty == ty.id && !root.device)?;
        let document = format!("root-{}", root.ty);
        (on.doc == document).then(|| {
            root.published
                .clone()
                .unwrap_or_else(|| crate::naming::resource_id(app, &document))
        })
    };
    let resource = if meta.targets_of(&declared.params).is_empty() {
        crate::naming::package_resource_id(app)
    } else {
        match aref.args.first() {
            Some(Value::Ref(on)) => published_root(&on.target)
                .unwrap_or_else(|| crate::call::address_of(app, &on.target)),
            _ => crate::naming::package_resource_id(app),
        }
    };
    Some(ActionAddress::new(resource, name))
}

/// What the press of `aref`, an action of `app`'s, gives the action besides the resource it runs
/// on: every argument after the first by its parameter's name, as an agent or another device
/// calls it, and nothing for an action given nothing more. It is the call [`arguments`] makes
/// with no field to fill.
pub(super) fn argument(host: &Host, app: &str, aref: &ActionRef) -> InvokeArgument {
    arguments(host, app, aref, &[])
        .and_then(|press| press.fill(&std::collections::BTreeMap::new()).ok())
        .unwrap_or_default()
}

/// The call a press of `aref`, an action of `app`'s, makes, as the person sees it: where the action
/// is published, each argument the view gave it as the value it was drawn with, and each of the
/// form's `fields` as the field whose text the person typed. The one way a press's call is built:
/// the window signs it with the texts it showed, the instance tells the dispatch the call it
/// fills, and whoever decides the press fills it again ([`PressArguments::fill`]).
///
/// `None` for an action no package of `app`'s declares, and for one the view gives a value that
/// only the moment of the press says (what an event carries, what a field held then), which is
/// no part of what the person saw.
pub(crate) fn arguments(
    host: &Host,
    app: &str,
    aref: &ActionRef,
    fields: &[super::form::Field],
) -> Option<PressArguments> {
    use crate::runtime::meta::parse_ty;
    let address = address(host, app, aref)?;
    let package = host.loaded(app)?;
    let meta = &package.meta;
    let declared = meta
        .actions
        .iter()
        .find(|action| action.id == aref.action)?;
    let owner = |other: &str| {
        host.loaded(other)
            .map(|package| package.meta.clone())
            .ok_or_else(|| format!("no package of {other} is loaded"))
    };
    let mut slots = Vec::new();
    let skip = usize::from(!meta.targets_of(&declared.params).is_empty());
    for (at, param) in declared.params.iter().enumerate().skip(skip) {
        if let Some(field) = fields.iter().find(|field| field.at == at) {
            // A case that carries values is no single text a field shows.
            match parse_ty(&param.ty, &meta.app) {
                Ok(crate::runtime::meta::Ty::Enum(key))
                    if meta.enums.iter().any(|declared| {
                        declared.name == key.name
                            && declared.variants.iter().any(|case| !case.fields.is_empty())
                    }) =>
                {
                    return None;
                }
                Ok(_) => {}
                // A type the package's own load should have read: the field keeps its text, and
                // the reason is said so a broken package is fixed where it is written.
                Err(error) => tracing::warn!(
                    %error,
                    app = %meta.app,
                    param = %param.name,
                    "a press field's declared type does not read"
                ),
            }
            slots.push((
                param.name.clone(),
                PressSlot::Field {
                    key: field.key.clone(),
                    ty: field.field_type.clone(),
                },
            ));
            continue;
        }
        let Some(value) = aref.args.get(at) else {
            continue;
        };
        match value {
            Value::Missing => continue,
            Value::Event
            | Value::EventPart(_)
            | Value::EventPress
            | Value::State { .. }
            | Value::AtEvent { .. } => return None,
            _ => {}
        }
        let Ok(ty) = parse_ty(&param.ty, &meta.app) else {
            continue;
        };
        if let Ok(value) = crate::host::argument_json(&owner, meta, value, &ty) {
            slots.push((param.name.clone(), PressSlot::Fixed(value)));
        }
    }
    // A press carries the same source as a call made in code. Without it a
    // comment reaches Discussion but belongs to no resource's thread.
    if let Some((name, source)) =
        crate::call::made_from(aref.from.as_ref(), crate::runtime::ResourceRef::id_string)
    {
        slots.push((name, PressSlot::Fixed(source)));
    }
    Some(PressArguments { address, slots })
}

/// The call a press of `aref` makes ([`arguments`]), as the host that lays the app's view out
/// writes it on the control that runs it, so the press a person signs is for that call and no
/// other. `None` for an action no package of the app's declares, which no press of the app's
/// runs, and for one no press is signed for.
pub(crate) fn call(host: &Host, aref: &ActionRef) -> Option<PressArguments> {
    let app = host.find_in_packages(|package| {
        package
            .meta
            .actions
            .iter()
            .any(|action| action.id == aref.action)
            .then(|| package.meta.app.clone())
    })?;
    arguments(host, &app, aref, &[])
}

impl super::Instance {
    /// Publish a picker callback with its bound receiver and chosen files.
    ///
    /// # Errors
    /// The picker returned incompatible files or the action is unavailable.
    pub fn chosen_files(
        &self,
        choice: crate::runtime::view_instance::FileChoice,
        files: Vec<crate::runtime::FileValue>,
    ) -> Result<Option<(ActionAddress, serde_json::Value)>, String> {
        let Some(action) = choice.answer(files).map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        let press = self
            .host()
            .and_then(|host| call(&host, &action))
            .ok_or("This file action is unavailable.")?;
        let InvokeArgument::Json(args) = press
            .fill(&std::collections::BTreeMap::new())
            .map_err(|error| error.to_string())?
        else {
            return Err("This action cannot receive files.".into());
        };
        Ok(Some((press.address, serde_json::Value::Object(args))))
    }

    /// A resource composer's published call, for a window whose workspace
    /// runs it. Only the signed press arguments supply the source.
    #[must_use]
    pub fn submission(&self, action: &ActionRef) -> Option<(ActionAddress, serde_json::Value)> {
        let action = action.acting();
        if action.from.is_none() && self.app() != "so.tilo.assistant" {
            return None;
        }
        let press = call(&self.host()?, action)?;
        // A direct question has no source document. Wait for the workspace
        // before displaying a private message even on the first turn.
        if action.from.is_none()
            && !matches!(
                press.address.action.as_str(),
                "write_to" | "send_with_files" | "ask_in_thread"
            )
        {
            return None;
        }
        let InvokeArgument::Json(args) = press.fill(&std::collections::BTreeMap::new()).ok()?
        else {
            return None;
        };
        Some((press.address, serde_json::Value::Object(args)))
    }
}

/// Begin the press of `aref` through `calls`, when it is a press of `app`'s action: the call it
/// runs as, where it is published, and what it is given there.
pub(super) fn begin(
    calls: Option<&dyn PressCalls>,
    host: &Host,
    app: &str,
    aref: &ActionRef,
) -> Option<(InvocationId, ActionAddress, InvokeArgument)> {
    let calls = calls?;
    let owner = if address(host, app, aref).is_some() {
        app.to_owned()
    } else {
        host.find_in_packages(|package| {
            package
                .meta
                .actions
                .iter()
                .any(|action| action.id == aref.action)
                .then(|| package.meta.app.clone())
        })?
    };
    let address = address(host, &owner, aref)?;
    calls
        // The press the window said the control's event came with.
        .begin(
            &address,
            tilo_actions::remote::press_points::take_for_call(),
        )
        .map(|invocation| (invocation, address, argument(host, &owner, aref)))
}

/// The call a press of `aref` is on the dispatch, when it is `app`'s own action on one of its own
/// roots (`root shell: Shell`) that changes nothing but the app's records: the action at the
/// address the root is published under, with every argument after the root by its parameter's
/// name, as an agent or another device calls it. `None` for any other action: one that reaches
/// another app's actions or the session, one that reads this device (`uses files`), a scenario,
/// or one on a resource the session keeps (`origin: session.layout`) or on a record that is not a
/// root. A host that keeps the app's records in the person's workspace runs these there, so the
/// press is the person's change of their own records wherever they look at them.
pub(super) fn own_record_call(
    host: &Host,
    app: &str,
    aref: &ActionRef,
) -> Option<(ActionAddress, serde_json::Map<String, serde_json::Value>)> {
    use crate::runtime::meta::{Ty, parse_ty};
    let package = host.loaded(app)?;
    let meta = &package.meta;
    let declared = meta
        .actions
        .iter()
        .find(|action| action.id == aref.action)?;
    if declared.scenario
        || !declared.uses.is_empty()
        || declared.reaches.iter().any(|reach| !reach.own)
    {
        return None;
    }
    let Ok(Ty::Record(key)) = parse_ty(&declared.params.first()?.ty, &meta.app) else {
        return None;
    };
    if key.app != meta.app {
        return None;
    }
    let ty = meta.type_named(&key.name)?;
    if ty.origin.is_some() {
        return None;
    }
    let root = meta
        .named_roots
        .iter()
        .find(|root| root.ty == ty.id && !root.device)?;
    let resource = root
        .published
        .clone()
        .unwrap_or_else(|| crate::naming::resource_id(app, &format!("root-{}", root.ty)));
    let owner = |other: &str| {
        host.loaded(other)
            .map(|package| package.meta.clone())
            .ok_or_else(|| format!("no package of {other} is loaded"))
    };
    let mut arguments = serde_json::Map::new();
    for (param, value) in declared.params.iter().zip(&aref.args).skip(1) {
        let ty = parse_ty(&param.ty, &meta.app).ok()?;
        let value = crate::host::argument_json(&owner, meta, value, &ty).ok()?;
        arguments.insert(param.name.clone(), value);
    }
    arguments.extend(crate::call::made_from(
        aref.from.as_ref(),
        crate::runtime::ResourceRef::id_string,
    ));
    Some((
        ActionAddress::new(resource, declared.name.clone()),
        arguments,
    ))
}

#[cfg(test)]
mod tests {
    use crate::runtime::meta::{EnumMeta, Meta, VariantMeta, parse_ty};

    #[test]
    fn a_provisional_receiver_requires_one_returned_resource() {
        use super::{PressOutcome, Value};
        use crate::runtime::value::ResourceRef;
        let root = ResourceRef::root("root-chats", "Chats");
        let first = root.item("a", "Channel");
        let second = root.item("b", "Channel");
        let made = |value| PressOutcome::Done(value).made_resource().cloned();
        assert_eq!(made(Value::none()), None);
        assert_eq!(made(Value::List(vec![])), None);
        assert_eq!(made(Value::resource(&first)), Some(first.clone()));
        assert_eq!(
            made(Value::some(Value::List(vec![Value::resource(&second)]))),
            Some(second.clone())
        );
        assert_eq!(
            made(Value::List(vec![
                Value::resource(&first),
                Value::some(Value::resource(&second))
            ])),
            None
        );
    }

    /// A press of an action on one of the app's own roots names the root's document, whichever
    /// form of the root the view passed the action: the dispatch publishes the action there.
    #[test]
    fn a_press_of_a_roots_action_names_the_roots_document() {
        use crate::runtime::ids::MemberId;
        use tilolang::IdsLock;

        const SOURCE: &str = r#"app test.press "P"
type Item { name: Text }
root items: Item
default view items for Item
view items(i: Item) { text("Items") }
action rename(i: Item, name: Text) { i.name = name }
"#;
        let host =
            crate::host::Host::new(crate::runtime::Actor::from(MemberId::person("ada")), || {
                None
            })
            .unwrap();
        let compiled = tilolang::compile_package(SOURCE, &IdsLock::new(), &[])
            .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
        host.load_compiled(&compiled).unwrap();
        let action = compiled
            .meta
            .actions
            .iter()
            .find(|action| action.name == "rename")
            .unwrap()
            .id
            .clone();
        let root = host.root_of("test.press").unwrap();
        let aref =
            crate::runtime::ActionRef::new(action, vec![crate::runtime::Value::resource(&root)]);
        let address = super::address(&host, "test.press", &aref).unwrap();
        let ty = compiled
            .meta
            .types
            .iter()
            .find(|ty| ty.name == "Item")
            .unwrap()
            .id
            .clone();
        assert_eq!(
            address.resource,
            format!("tl:test.press:root-{ty}"),
            "the press names the root's document, not the record the view passed"
        );
        assert_eq!(address.action, "rename");

        let linked = aref.made_from(Some(&root));
        let super::InvokeArgument::Json(args) = super::argument(&host, "test.press", &linked)
        else {
            panic!("the press lost its source");
        };
        let source = args
            .get(tilo_actions::params::FROM_ARGUMENT)
            .and_then(tilo_actions::params::MadeFrom::from_json)
            .unwrap();
        assert_eq!(source.resource, root.id_string());
        assert_eq!(source.kind, crate::resources::kinds::kind_of_type(&root.ty));
    }

    /// Every field a form asks for is one whose text the person's press signs, so a form's submit
    /// is the call the person saw: a form that gains a field typed out as a structured value (a
    /// list, a map, a document) fails here before its submit turns into a question. A person is
    /// picked from the members the window draws, and is the one field no press carries yet.
    #[test]
    fn every_field_a_form_asks_for_is_one_a_press_carries() {
        let case = |name: &str, fields| VariantMeta {
            id: name.to_owned(),
            name: name.to_owned(),
            doc: String::new(),
            label: String::new(),
            icon: None,
            tone: None,
            fields,
        };
        let meta = Meta {
            app: "so.tilo.test".to_owned(),
            enums: vec![EnumMeta {
                id: "Priority".to_owned(),
                name: "Priority".to_owned(),
                doc: String::new(),
                tag: None,
                variants: vec![case("low", Vec::new()), case("high", Vec::new())],
            }],
            ..Meta::default()
        };
        let mut asked = Vec::new();
        for ty in [
            "Int",
            "Float",
            "Bool",
            "Text",
            "RichText",
            "Date",
            "Time",
            "Duration",
            "Identifier",
            "Actor",
            "Json",
            "Bytes",
            "File",
            "Priority",
            "Option<Text>",
            "Option<Time>",
            "Option<Option<Text>>",
            "List<Text>",
            "Set<Text>",
            "Map<Text>",
            "List<Priority>",
        ] {
            let parsed = parse_ty(ty, &meta.app).unwrap_or_else(|why| panic!("{ty}: {why}"));
            if !crate::runtime::platform::form_asks(&meta, ty) {
                continue;
            }
            asked.push(ty);
            let field = crate::surface::field_type_of_type(
                &meta,
                ty,
                &mut tilo_actions::surface::TypeSet::default(),
            );
            assert!(
                tilo_actions::remote::press_arguments::carries(&field)
                    || parsed == crate::runtime::meta::Ty::Actor,
                "a form asks for {ty} ({field:?}), which no press carries"
            );
        }
        assert!(
            asked.contains(&"Time") && asked.contains(&"Priority"),
            "{asked:?}"
        );
    }
}
