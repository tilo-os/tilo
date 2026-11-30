//! What an application publishes of its actions: its catalogue entries, what
//! an app offers while it is closed, and the fields a resource's own actions
//! carry.
//!
//! An action is one shape everywhere: the app surveys it into an
//! [`ActionDescriptor`](crate::ActionDescriptor), the wire carries that
//! shape, and the broker admits it as that.

use crate::{
    ActionAddress, ActionContract, ActionDescriptor, ActionParam, Collects, ExecutionLocus,
    InputSpec, OperationKind, ResourceSemanticIdentity,
};

/// One action an app offers while it is closed, as its manifest's `[[offers]]` declare it:
/// what the app's code publishes on an empty document, written there by `tilolang surface`.
/// Invoking one launches the app, and the action it then publishes admits the invocation.
#[derive(Clone, Debug)]
pub struct Offer<'a> {
    pub resource: &'a str,
    pub resource_kind: &'a str,
    pub action: &'a str,
    pub label: &'a str,
    pub description: Option<&'a str>,
    pub kind: crate::ActionKind,
    pub operation: OperationKind,
    /// A person confirms it first.
    pub confirm: bool,
    /// The values it asks for before it can run: one line each, or several a small form fills.
    pub asks: Vec<OfferParam<'a>>,
    pub keywords: Vec<&'a str>,
    pub icon: Option<&'a str>,
}

/// One value an offered action asks for: its name, the type it takes (`text`, `secret`,
/// `integer`…) and the words a person reads beside the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfferParam<'a> {
    pub name: &'a str,
    pub ty: &'a str,
    pub description: Option<&'a str>,
}

impl OfferParam<'_> {
    /// The type the parameter takes, as [`ParamType`](crate::ParamType) spells it: text for a
    /// value whose words are unknown here.
    #[must_use]
    pub fn param_type(&self) -> crate::ParamType {
        match self.ty {
            "integer" => crate::ParamType::Integer,
            "number" => crate::ParamType::Number,
            "boolean" => crate::ParamType::Boolean,
            "object" => crate::ParamType::Object,
            "array" => crate::ParamType::Array,
            "resource" => crate::ParamType::Resource,
            "datetime" => crate::ParamType::DateTime,
            "secret" => crate::ParamType::Secret,
            _ => crate::ParamType::Text,
        }
    }
}

impl ActionDescriptor {
    /// What `offer` of the app called `app_name` publishes, as offered while the app is closed.
    #[must_use]
    pub fn offered(offer: &Offer<'_>, app_name: &str) -> Self {
        use crate::{ActionKind, ConfirmationPolicy, RiskLevel};
        let (risk, confirmation) = match (offer.confirm, offer.kind) {
            (true, _) => (RiskLevel::Destructive, ConfirmationPolicy::Confirm),
            (false, ActionKind::Read) => (RiskLevel::None, ConfirmationPolicy::None),
            (false, _) => (RiskLevel::Low, ConfirmationPolicy::None),
        };
        let params: Vec<ActionParam> = offer
            .asks
            .iter()
            .map(|asked| {
                let mut param = ActionParam::required_owned(
                    "",
                    asked.param_type(),
                    asked.description.unwrap_or_default().to_owned(),
                );
                param.name = asked.name.to_owned().into();
                param
            })
            .collect();
        Self {
            address: ActionAddress::new(offer.resource, offer.action),
            semantic_identity: None,
            resource_kind: offer.resource_kind.to_owned(),
            resource_label: app_name.to_owned(),
            action_label: offer.label.to_owned(),
            keywords: offer
                .keywords
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            did: None,
            icon: offer.icon.map(str::to_owned),
            description: offer.description.map(str::to_owned),
            state: crate::ActionState::default(),
            locus: ExecutionLocus::ClientLocal,
            kind: offer.operation,
            input: if params.is_empty() {
                InputSpec::None
            } else {
                InputSpec::Text {
                    prompt: offer.label.to_owned(),
                    placeholder: String::new(),
                    collects: Collects::Words,
                }
            },
            params,
            contract: ActionContract {
                kind: offer.kind,
                risk,
                confirmation,
                ..ActionContract::default()
            },
            view: None,
        }
    }

    /// Whether this action, read from the app that published it, names a
    /// semantic identity only of its own kind and in bounds.
    pub fn check(&self) -> Result<(), String> {
        if self.semantic_identity.as_ref().is_some_and(|identity| {
            identity.kind.len() > ResourceSemanticIdentity::MAX_KIND_BYTES
                || identity.key.len() > ResourceSemanticIdentity::MAX_KEY_BYTES
                || !identity.is_valid()
                || identity.kind != self.resource_kind
        }) {
            return Err(format!(
                "action `{}`/`{}`: invalid resource semantic identity",
                self.address.resource, self.address.action
            ));
        }
        Ok(())
    }
}

/// The fields of a resource every one of its actions carries.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ResourceFields {
    pub resource_kind: String,
    pub resource_label: String,
    pub semantic_identity: Option<ResourceSemanticIdentity>,
    /// The workspace holding the resource when it is not the one the publishing window is open
    /// in ([`crate::ResourceSpec::workspace`]): that workspace admits its actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

/// Starts a mark in a catalogue entry's text: [`LABEL_MARK`] after it stands
/// for the resource's label, and a second one for itself.
const MARK: char = '\u{1}';
const LABEL_MARK: char = 'L';

/// `text` with every `label` in it that stands as words of its own marked, so
/// one entry serves every resource whose words differ only by its name
/// ("Focus Chat", "Focus Notes").
fn mark_label(text: &str, label: &str) -> String {
    let escaped = text.replace(MARK, "\u{1}\u{1}");
    if label.is_empty() || label.contains(MARK) {
        return escaped;
    }
    let mut out = String::with_capacity(escaped.len());
    let mut from = 0;
    for (at, _) in escaped.match_indices(label) {
        let end = at.saturating_add(label.len());
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let before = escaped.get(..at).and_then(|text| text.chars().next_back());
        let after = escaped.get(end..).and_then(|text| text.chars().next());
        if word(before) || word(after) {
            continue;
        }
        out.push_str(escaped.get(from..at).unwrap_or_default());
        out.push(MARK);
        out.push(LABEL_MARK);
        from = end;
    }
    out.push_str(escaped.get(from..).unwrap_or_default());
    out
}

/// [`mark_label`] undone for the resource labelled `label`.
fn unmark_label(text: &str, label: &str) -> String {
    if !text.contains(MARK) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len().saturating_add(label.len()));
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != MARK {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(LABEL_MARK) => out.push_str(label),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

impl ActionDescriptor {
    /// The catalogue entry of this action, which every resource of its kind
    /// shares: everything but its resource's own fields, which a
    /// [`ResourceFields`] carries, with the resource's label in its words
    /// marked. Its state stays: keys and toggles are its type's, and a badge
    /// is shown on the row, so rows with the same badge share the entry.
    /// [`Self::on_resource`] gives the action back.
    #[must_use]
    pub fn shape(&self) -> Self {
        self.clone().into_shape()
    }

    /// [`Self::shape`], made of `self` rather than of a copy of it.
    #[must_use]
    pub fn into_shape(mut self) -> Self {
        let label = std::mem::take(&mut self.resource_label);
        self.address.resource.clear();
        self.semantic_identity = None;
        self.resource_kind.clear();
        self.map_words(|text| mark_label(text, &label));
        self
    }

    /// Whether the words of `self`, a [`Self::shape`], name the resource it is
    /// offered on: only then do they read differently from one resource to the
    /// next ([`Self::on_resource`]).
    #[must_use]
    pub fn words_name_resource(&self) -> bool {
        let marked = |text: &str| text.contains(MARK);
        marked(&self.action_label)
            || self.description.as_deref().is_some_and(marked)
            || matches!(&self.input, InputSpec::Text { prompt, placeholder, .. }
                if marked(prompt) || marked(placeholder))
            || self.params.iter().any(|param| marked(&param.description))
    }

    /// The action `self`, a [`Self::shape`], is on the resource `resource`
    /// with `fields`.
    #[must_use]
    pub fn on_resource(&self, resource: &str, fields: &ResourceFields) -> Self {
        let mut action = Self {
            address: ActionAddress::new(resource, &self.address.action),
            semantic_identity: fields.semantic_identity.clone(),
            resource_kind: fields.resource_kind.clone(),
            resource_label: fields.resource_label.clone(),
            ..self.clone()
        };
        action.map_words(|text| unmark_label(text, &fields.resource_label));
        action
    }

    /// Apply `map` to the words it shows: its label, description, input and
    /// parameter descriptions.
    fn map_words(&mut self, map: impl Fn(&str) -> String) {
        self.action_label = map(&self.action_label);
        if let Some(description) = &mut self.description {
            *description = map(description);
        }
        if let InputSpec::Text {
            prompt,
            placeholder,
            ..
        } = &mut self.input
        {
            *prompt = map(prompt);
            *placeholder = map(placeholder);
        }
        for param in &mut self.params {
            param.description = map(&param.description).into();
        }
    }

    #[must_use]
    pub fn resource_fields(&self) -> ResourceFields {
        ResourceFields {
            resource_kind: self.resource_kind.clone(),
            resource_label: self.resource_label.clone(),
            semantic_identity: self.semantic_identity.clone(),
            workspace: None,
        }
    }
}

/// How an action an application publishes crosses the app ↔ runtime interface: its directory
/// rows and surface publications carry each action as [`wire::PublishedAction`], the wire form
/// the interface's version fixes, while both sides hold it as an [`ActionDescriptor`]. A
/// carrier's field names this module (or [`wire::option`], [`wire::keyed`]) in its
/// `#[serde(with = ...)]`, so the conversion happens there and nowhere else.
///
/// The descriptor's own serde form belongs to other interfaces (the peer catalogue, a tree's
/// listing): changing one never moves the other, and `tools/policy/check_interfaces.py`
/// records [`wire::PublishedAction`] as what these fields carry.
pub mod wire {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::{
        ActionAddress, ActionContract, ActionDescriptor, ActionParam, ActionState, Collects,
        ExecutionLocus, InputSpec, OperationKind, ResourceSemanticIdentity, ResourceViewDescriptor,
    };

    /// One inert action an application publishes, without execution authority.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct PublishedAction {
        pub resource: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub semantic_identity: Option<ResourceSemanticIdentity>,
        pub action: String,
        pub resource_kind: String,
        pub resource_label: String,
        pub action_label: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub keywords: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub did: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub icon: Option<String>,
        pub description: Option<String>,
        #[serde(default, skip_serializing_if = "ActionState::is_empty")]
        pub state: ActionState,
        pub operation_kind: OperationKind,
        pub params: Vec<ActionParam>,
        pub contract: ActionContract,
        pub view: Option<ResourceViewDescriptor>,
        pub input: PublishedInput,
    }

    /// What one published action's invocation must carry ([`InputSpec`] on the wire).
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub enum PublishedInput {
        None,
        Text {
            prompt: String,
            placeholder: String,
            /// Whether that text names content already in this machine's store rather than
            /// words somebody says ([`Collects::Content`]).
            wants_content: bool,
        },
    }

    impl From<&ActionDescriptor> for PublishedAction {
        fn from(descriptor: &ActionDescriptor) -> Self {
            Self {
                resource: descriptor.address.resource.clone(),
                semantic_identity: descriptor.semantic_identity.clone(),
                action: descriptor.address.action.clone(),
                resource_kind: descriptor.resource_kind.clone(),
                resource_label: descriptor.resource_label.clone(),
                action_label: descriptor.action_label.clone(),
                keywords: descriptor.keywords.clone(),
                did: descriptor.did.clone(),
                icon: descriptor.icon.clone(),
                description: descriptor.description.clone(),
                state: descriptor.state.clone(),
                operation_kind: descriptor.kind,
                params: descriptor.params.clone(),
                contract: descriptor.contract.clone(),
                view: descriptor.view.clone(),
                input: match &descriptor.input {
                    InputSpec::None => PublishedInput::None,
                    InputSpec::Text {
                        prompt,
                        placeholder,
                        collects,
                    } => PublishedInput::Text {
                        prompt: prompt.clone(),
                        placeholder: placeholder.clone(),
                        wants_content: *collects == Collects::Content,
                    },
                },
            }
        }
    }

    /// The descriptor a published action reads as. The wire carries no locus: an application's
    /// action is applied by the client that invoked it.
    impl From<PublishedAction> for ActionDescriptor {
        fn from(action: PublishedAction) -> Self {
            Self {
                address: ActionAddress::new(&action.resource, &action.action),
                semantic_identity: action.semantic_identity,
                resource_kind: action.resource_kind,
                resource_label: action.resource_label,
                action_label: action.action_label,
                keywords: action.keywords,
                did: action.did,
                icon: action.icon,
                description: action.description,
                state: action.state,
                locus: ExecutionLocus::ClientLocal,
                kind: action.operation_kind,
                contract: action.contract,
                input: match action.input {
                    PublishedInput::None => InputSpec::None,
                    PublishedInput::Text {
                        prompt,
                        placeholder,
                        wants_content,
                    } => InputSpec::Text {
                        prompt,
                        placeholder,
                        collects: if wants_content {
                            Collects::Content
                        } else {
                            Collects::Words
                        },
                    },
                },
                params: action.params,
                view: action.view,
            }
        }
    }

    /// # Errors
    /// The serializer refuses the action.
    pub fn serialize<S: Serializer>(
        descriptor: &ActionDescriptor,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        PublishedAction::from(descriptor).serialize(serializer)
    }

    /// # Errors
    /// What is read is not a published action.
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<ActionDescriptor, D::Error> {
        PublishedAction::deserialize(deserializer).map(Into::into)
    }

    /// An optional published action.
    pub mod option {
        use super::{ActionDescriptor, PublishedAction};
        use serde::{Deserialize, Deserializer, Serialize, Serializer};

        /// # Errors
        /// The serializer refuses the action.
        pub fn serialize<S: Serializer>(
            descriptor: &Option<ActionDescriptor>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            descriptor
                .as_ref()
                .map(PublishedAction::from)
                .serialize(serializer)
        }

        /// # Errors
        /// What is read is neither nothing nor a published action.
        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<ActionDescriptor>, D::Error> {
            Option::<PublishedAction>::deserialize(deserializer)
                .map(|action| action.map(Into::into))
        }
    }

    /// Published actions, each under a key of its own.
    pub mod keyed {
        use super::{ActionDescriptor, PublishedAction};
        use serde::{Deserialize, Deserializer, Serialize, Serializer};

        /// # Errors
        /// The serializer refuses a key or an action.
        pub fn serialize<K: Serialize, S: Serializer>(
            actions: &[(K, ActionDescriptor)],
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            serializer.collect_seq(
                actions
                    .iter()
                    .map(|(key, descriptor)| (key, PublishedAction::from(descriptor))),
            )
        }

        /// # Errors
        /// What is read is not a list of keyed published actions.
        pub fn deserialize<'de, K: Deserialize<'de>, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Vec<(K, ActionDescriptor)>, D::Error> {
            Vec::<(K, PublishedAction)>::deserialize(deserializer).map(|actions| {
                actions
                    .into_iter()
                    .map(|(key, action)| (key, action.into()))
                    .collect()
            })
        }
    }
}
