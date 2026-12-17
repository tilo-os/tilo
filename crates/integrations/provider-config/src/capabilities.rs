//! What a hosted model can do: see pictures (`vision`) and call tools
//! (`tool_calling`).
//!
//! Three sources fill [`ModelDescriptor`]'s fields, in this order of
//! precedence:
//!
//! 1. The person, per model ([`CapabilitySource::Person`]). Nothing below
//!    replaces their answer.
//! 2. The provider's model list, where it says
//!    ([`from_listing`]): `OpenRouter`'s `architecture.input_modalities` and
//!    `supported_parameters`, Anthropic's `capabilities.image_input`,
//!    Gemini's `supportedGenerationMethods` and token limits, Mistral's
//!    `capabilities`, and the flags Moonshot, Requesty, Venice, DeepInfra,
//!    DeepSeek and xAI give.
//! 3. Tilo's table of known model families ([`family`]), for a list that
//!    says nothing (most OpenAI-compatible ones) and for a model named by
//!    hand.
//!
//! A model none of them knows keeps the defaults: no vision, and tool
//! calling assumed, so it is offered to agents and the provider's own
//! refusal names it.

use serde_json::Value;

use crate::{CapabilitySource, ModelDescriptor};

/// What one source says a model can do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub vision: Option<bool>,
    pub tool_calling: Option<bool>,
    pub context_window: Option<u32>,
    /// The model's own declared output limit: the most tokens one answer
    /// may take, reasoning and answer together.
    pub max_output_tokens: Option<u32>,
    /// The model's declared default reasoning effort level (`"low"`, `"medium"`, etc.).
    pub default_reasoning: Option<String>,
    /// The reasoning effort levels the model declares it supports, ordered lightest to heaviest.
    pub supported_reasoning: Option<Vec<String>>,
    /// Provider-declared display rank (lower ranks first, e.g. `ChatGPT` `priority`).
    pub priority: Option<i32>,
    /// Whether the provider marked this entry hidden/non-listable (`visibility: "hide"` or
    /// `supported_in_api: false`).
    pub hidden: bool,
}

impl Capabilities {
    const fn says_anything(&self) -> bool {
        self.vision.is_some() || self.tool_calling.is_some()
    }
}

/// Canonical reasoning effort ordering from lightest to heaviest.
const EFFORT_ORDER: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh"];

/// Normalize a provider reasoning effort token to Tilo's canonical level names.
fn normalize_effort(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "none" | "off" | "disabled" => Some("none".to_string()),
        "minimal" => Some("minimal".to_string()),
        "low" => Some("low".to_string()),
        "medium" | "med" | "normal" => Some("medium".to_string()),
        "high" => Some("high".to_string()),
        "xhigh" | "extra_high" | "extra-high" | "max" | "very_high" => Some("xhigh".to_string()),
        _ => None,
    }
}

fn effort_rank(level: &str) -> usize {
    EFFORT_ORDER
        .iter()
        .position(|candidate| *candidate == level)
        .unwrap_or(EFFORT_ORDER.len())
}

fn canonicalize_efforts(levels: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = levels
        .into_iter()
        .filter_map(|raw| normalize_effort(&raw))
        .collect();
    out.sort_by_key(|level| effort_rank(level));
    out.dedup();
    out
}

/// Whether a model id names an internal, hidden-service, or retired non-selectable slug that
/// should be dropped from provider model lists (e.g. `codex-auto-review`, `gpt-reserve`).
/// Note: embedding/moderation/audio models stay in the provider list with `tool_calling: false`
/// so Settings and search workloads can inspect them, while interactive chat pickers filter by
/// `tool_calling`.
#[must_use]
pub fn is_excluded_chat_model(id: &str) -> bool {
    const EXCLUDED_SUBSTRINGS: &[&str] = &["auto-review", "-reserve", "computer-use-preview"];
    let lower = id.trim().to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    if name.is_empty() {
        return true;
    }
    if EXCLUDED_SUBSTRINGS
        .iter()
        .any(|needle| name.contains(needle))
    {
        return true;
    }
    matches!(name, "codex-auto-review" | "gpt-reserve")
}

/// What a model-list `entry` says about its model, in whichever of the
/// known shapes it uses. Fields it does not carry stay `None`.
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "parses all known provider model-listing capability shapes in one pass"
)]
pub fn from_listing(entry: &Value) -> Capabilities {
    let strings = |value: Option<&Value>| -> Option<Vec<String>> {
        value.and_then(Value::as_array).map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_ascii_lowercase)
                .collect()
        })
    };
    let flag = |object: Option<&Value>, keys: &[&str]| {
        keys.iter()
            .find_map(|key| object.and_then(|object| object.get(*key)))
            .and_then(|value| {
                // Anthropic nests `{ "supported": true }`; Mistral is flat.
                value
                    .as_bool()
                    .or_else(|| value.get("supported").and_then(Value::as_bool))
            })
    };
    let mut found = Capabilities::default();
    // Input modalities: OpenRouter and llama.cpp under `architecture`,
    // DeepSeek and xAI at the top.
    if let Some(modalities) = strings(
        entry
            .get("architecture")
            .and_then(|architecture| architecture.get("input_modalities")),
    )
    .or_else(|| strings(entry.get("input_modalities")))
    {
        found.vision = Some(modalities.iter().any(|modality| modality == "image"));
    }
    // OpenRouter: `supported_parameters`.
    if let Some(parameters) = strings(entry.get("supported_parameters")) {
        found.tool_calling = Some(parameters.iter().any(|parameter| parameter == "tools"));
    }
    // A capabilities object: Anthropic (`image_input`), Mistral (`vision`,
    // `function_calling`), Venice (`model_spec.capabilities`), LM Studio
    // (`trained_for_tool_use`); and flat flags: Moonshot
    // (`supports_image_in`), Requesty (`supports_vision`,
    // `supports_tool_calling`).
    let capabilities = entry.get("capabilities").or_else(|| {
        entry
            .get("model_spec")
            .and_then(|spec| spec.get("capabilities"))
    });
    if found.vision.is_none() {
        found.vision = flag(capabilities, &["image_input", "vision", "supportsVision"])
            .or_else(|| flag(Some(entry), &["supports_image_in", "supports_vision"]));
    }
    if found.tool_calling.is_none() {
        found.tool_calling = flag(
            capabilities,
            &[
                "tool_use",
                "function_calling",
                "supportsFunctionCalling",
                "trained_for_tool_use",
            ],
        )
        .or_else(|| flag(Some(entry), &["supports_tool_calling"]));
    }
    // DeepInfra tags its vision models.
    if found.vision.is_none()
        && let Some(tags) = strings(entry.get("metadata").and_then(|meta| meta.get("tags")))
    {
        found.vision = Some(tags.iter().any(|tag| tag == "vision"));
    }
    // Gemini's native list: a model that cannot generate content cannot
    // plan (an embedding model, say).
    if let Some(methods) = strings(entry.get("supportedGenerationMethods"))
        && !methods.iter().any(|method| method == "generatecontent")
    {
        found.tool_calling = Some(false);
    }
    let metadata = entry.get("metadata");
    found.context_window = [
        "context_length",
        "context_window",
        "max_context_length",
        "max_input_tokens",
        "inputTokenLimit",
        "context_size",
    ]
    .iter()
    .find_map(|key| {
        entry
            .get(*key)
            .or_else(|| metadata.and_then(|meta| meta.get(*key)))
            .and_then(Value::as_u64)
    })
    .and_then(|tokens| u32::try_from(tokens).ok());
    // What the model itself declares one answer may take: OpenRouter's
    // `top_provider.max_completion_tokens`, Gemini's `outputTokenLimit`, and
    // the limits most OpenAI-compatible lists publish.
    found.max_output_tokens = [
        "max_completion_tokens",
        "max_output_tokens",
        "outputTokenLimit",
        "max_tokens",
    ]
    .iter()
    .find_map(|key| {
        entry
            .get(*key)
            .or_else(|| {
                entry
                    .get("top_provider")
                    .and_then(|provider| provider.get(*key))
            })
            .or_else(|| metadata.and_then(|meta| meta.get(*key)))
            .and_then(Value::as_u64)
    })
    .and_then(|tokens| u32::try_from(tokens).ok())
    .filter(|tokens| *tokens > 0);
    // Visibility / listing filter (ChatGPT `/backend-api/codex/models` uses `visibility: "hide"`
    // and `supported_in_api: false` for internal/retired slugs such as `codex-auto-review`).
    if entry
        .get("visibility")
        .and_then(Value::as_str)
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "hide" | "hidden" | "internal"
            )
        })
        || entry
            .get("supported_in_api")
            .and_then(Value::as_bool)
            .is_some_and(|supported| !supported)
    {
        found.hidden = true;
    }
    found.priority = entry
        .get("priority")
        .and_then(Value::as_i64)
        .and_then(|p| i32::try_from(p).ok());
    let reasoning_obj = entry.get("reasoning");
    found.default_reasoning = [
        "default_reasoning_level",
        "default_reasoning_effort",
        "defaultReasoningLevel",
        "defaultReasoningEffort",
    ]
    .iter()
    .find_map(|key| entry.get(*key).and_then(Value::as_str))
    .or_else(|| {
        reasoning_obj.and_then(|obj| {
            obj.get("default_effort")
                .or_else(|| obj.get("default_level"))
                .or_else(|| obj.get("default"))
                .and_then(Value::as_str)
        })
    })
    .and_then(normalize_effort);
    let raw_supported = [
        "supported_reasoning_levels",
        "supported_reasoning_efforts",
        "supportedReasoningLevels",
        "supportedReasoningEfforts",
    ]
    .iter()
    .find_map(|key| entry.get(*key).and_then(Value::as_array))
    .or_else(|| {
        reasoning_obj.and_then(|obj| {
            obj.get("supported_efforts")
                .or_else(|| obj.get("supported_levels"))
                .or_else(|| obj.get("levels"))
                .and_then(Value::as_array)
        })
    });
    if let Some(items) = raw_supported {
        let parsed: Vec<String> = items
            .iter()
            .filter_map(|item| {
                item.as_str().map(str::to_owned).or_else(|| {
                    item.get("effort")
                        .or_else(|| item.get("level"))
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
            })
            .collect();
        let levels = canonicalize_efforts(parsed);
        if !levels.is_empty() {
            found.supported_reasoning = Some(levels);
        }
    }
    found
}

/// One row of the family table: models whose id contains `pattern`, or
/// starts with it after a `^` (after any `vendor/` or `models/` prefix,
/// case-folded).
struct Family {
    pattern: &'static str,
    vision: bool,
    tool_calling: bool,
}

const fn family_row(pattern: &'static str, vision: bool, tool_calling: bool) -> Family {
    Family {
        pattern,
        vision,
        tool_calling,
    }
}

/// Known model families, most specific first: the first row whose pattern
/// the id contains decides.
const FAMILIES: &[Family] = &[
    // Models that do not chat: never a planner.
    family_row("embed", false, false),
    family_row("rerank", false, false),
    family_row("moderation", false, false),
    family_row("whisper", false, false),
    family_row("transcribe", false, false),
    family_row("tts", false, false),
    family_row("dall-e", false, false),
    family_row("gpt-image", false, false),
    family_row("imagen", false, false),
    family_row("flux", false, false),
    family_row("stable-diffusion", false, false),
    // Perplexity's Sonar searches the web itself and takes no tools.
    family_row("sonar", false, false),
    // Reasoning models without tools.
    family_row("^o1-mini", false, false),
    family_row("^o1-preview", false, false),
    family_row("deepseek-r1-distill", false, false),
    // Vision variants of text families, before their families.
    family_row("-vl", true, true),
    family_row("vl-", true, true),
    family_row("qvq", true, false),
    family_row("vision", true, true),
    family_row("pixtral", true, true),
    family_row("glm-4.5v", true, true),
    family_row("glm-4.6v", true, true),
    family_row("glm-4v", true, true),
    family_row("llava", true, false),
    // Anthropic: every Claude 3 and later sees and calls tools.
    family_row("claude", true, true),
    // OpenAI.
    family_row("gpt-oss", false, true),
    family_row("gpt-3.5", false, true),
    family_row("gpt-4o", true, true),
    family_row("gpt-4.1", true, true),
    family_row("gpt-4-turbo", true, true),
    family_row("gpt-4", false, true),
    family_row("gpt-5", true, true),
    family_row("gpt-6", true, true),
    family_row("codex", true, true),
    family_row("^o1", true, true),
    family_row("^o3", true, true),
    family_row("^o4", true, true),
    // Google.
    family_row("gemini-decision", true, false),
    family_row("gemma-3", true, false),
    family_row("gemma", false, false),
    family_row("gemini", true, true),
    // xAI.
    family_row("grok-4", true, true),
    family_row("grok-3", false, true),
    family_row("grok-code", false, true),
    family_row("grok", false, true),
    // Mistral.
    family_row("mistral-medium", true, true),
    family_row("mistral-small", true, true),
    family_row("mistral-large", false, true),
    family_row("magistral", false, true),
    family_row("devstral", false, true),
    family_row("codestral", false, true),
    family_row("ministral", false, true),
    // Meta.
    family_row("llama-4", true, true),
    family_row("llama4", true, true),
    family_row("llama-3.3", false, true),
    family_row("llama-3.1", false, true),
    // Open-weight families that call tools but see nothing.
    family_row("deepseek", false, true),
    family_row("qwen", false, true),
    family_row("qwq", false, true),
    family_row("kimi", false, true),
    family_row("moonshot", false, true),
    family_row("glm", false, true),
    family_row("minimax", false, true),
    family_row("command-a-vision", true, false),
    family_row("command-a", false, true),
    family_row("command-r", false, true),
    family_row("hermes", false, true),
    family_row("nemotron", false, true),
];

/// What Tilo's family table knows about model `id`, `None` for a family it
/// does not know.
#[must_use]
pub fn family(id: &str) -> Option<Capabilities> {
    let id = id.to_ascii_lowercase();
    let name = id.rsplit('/').next().unwrap_or(&id);
    FAMILIES
        .iter()
        .find(|family| match family.pattern.strip_prefix('^') {
            Some(prefix) => name.starts_with(prefix),
            None => name.contains(family.pattern),
        })
        .map(|family| Capabilities {
            vision: Some(family.vision),
            tool_calling: Some(family.tool_calling),
            ..Capabilities::default()
        })
}

/// Known reasoning effort defaults and supported levels for model families whose `/models`
/// endpoint does not publish `default_reasoning_level` / `supported_reasoning_levels`.
#[must_use]
pub fn family_reasoning(id: &str) -> (Option<String>, Vec<String>) {
    let lower = id.trim().to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let levels = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    // Non-reasoning chat models: no configurable effort picker.
    if name.starts_with("gpt-4o")
        || name.starts_with("gpt-4.1")
        || name.starts_with("gpt-4-turbo")
        || name.starts_with("gpt-4-")
        || name == "gpt-4"
        || name.starts_with("gpt-3.5")
        || name.contains("claude-3-5")
        || name.contains("claude-3.5")
        || name.contains("claude-3-haiku")
        || name.contains("claude-3-sonnet")
        || name.contains("claude-3-opus")
        || name.starts_with("gemini-1.5")
        || name.starts_with("gemini-2.0")
    {
        return (None, Vec::new());
    }
    // OpenAI GPT-6 / GPT-5 / Codex reasoning families.
    if name.starts_with("gpt-6") || name.starts_with("gpt-5") || name.contains("codex") {
        if name.contains("mini") || name.contains("nano") {
            return (
                Some("medium".to_string()),
                levels(&["minimal", "low", "medium", "high"]),
            );
        }
        return (
            Some("medium".to_string()),
            levels(&["low", "medium", "high", "xhigh"]),
        );
    }
    // OpenAI o-series reasoning models.
    if name.starts_with("o3") || name.starts_with("o4") || name.starts_with("o1") {
        return (
            Some("medium".to_string()),
            levels(&["low", "medium", "high"]),
        );
    }
    // Anthropic Claude 3.7 / 4 / 4.5+ extended thinking models.
    if name.contains("claude-4")
        || name.contains("claude-opus-4")
        || name.contains("claude-sonnet-4")
        || name.contains("claude-haiku-4")
        || name.contains("claude-3-7")
        || name.contains("claude-3.7")
    {
        return (
            Some("medium".to_string()),
            levels(&["none", "low", "medium", "high", "xhigh"]),
        );
    }
    // Google Gemini 2.5 / 3 thinking models.
    if name.starts_with("gemini-3") || name.starts_with("gemini-2.5") {
        return (
            Some("medium".to_string()),
            levels(&["none", "low", "medium", "high"]),
        );
    }
    // DeepSeek R1 / Reasoner & xAI Grok reasoning models.
    if name.contains("deepseek-r1")
        || name.contains("deepseek-reasoner")
        || name.starts_with("grok-4")
        || name.starts_with("grok-3-mini")
    {
        return (
            Some("medium".to_string()),
            levels(&["low", "medium", "high"]),
        );
    }
    (None, Vec::new())
}

/// Ensure `model`'s `default_reasoning` and `supported_reasoning` are populated from its family
/// table when the provider listing (or an older cached profile on disk) omitted them.
pub fn apply_family_reasoning_if_missing(model: &mut ModelDescriptor) {
    if model.supported_reasoning.is_empty() && model.default_reasoning.is_none() {
        let (default_level, supported) = family_reasoning(&model.id);
        model.default_reasoning = default_level;
        model.supported_reasoning = supported;
    } else if !model.supported_reasoning.is_empty() {
        model.supported_reasoning =
            canonicalize_efforts(std::mem::take(&mut model.supported_reasoning));
        if let Some(def) = model
            .default_reasoning
            .as_deref()
            .and_then(normalize_effort)
        {
            if !model.supported_reasoning.iter().any(|l| l == &def) {
                model.supported_reasoning.push(def.clone());
                model.supported_reasoning =
                    canonicalize_efforts(std::mem::take(&mut model.supported_reasoning));
            }
            model.default_reasoning = Some(def);
        } else if let Some((Some(fam_def), _)) = Some(family_reasoning(&model.id))
            && model.supported_reasoning.iter().any(|l| l == &fam_def)
        {
            model.default_reasoning = Some(fam_def);
        } else {
            model.default_reasoning = model.supported_reasoning.first().cloned();
        }
    }
}

/// Extract the primary numeric version tuple `(major, minor, patch)` from a model slug for
/// newest-first sorting (e.g. `gpt-6.3-astra` -> `(6, 3, 0)`, `claude-opus-4-5` -> `(4, 5, 0)`).
fn extract_model_version(id: &str) -> (u32, u32, u32) {
    let lower = id.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let mut best = (0u32, 0u32, 0u32);
    let bytes = name.as_bytes();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_digit() {
            let start = i;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i = i.saturating_add(1);
            }
            let Some(Ok(major)) = name.get(start..i).map(str::parse::<u32>) else {
                continue;
            };
            // Skip dates (e.g. 20250514, 2025) and huge context/param counts (e.g. 70b, 128k).
            if major >= 100 {
                continue;
            }
            let mut minor = 0u32;
            let mut patch = 0u32;
            if let Some(&sep) = bytes.get(i)
                && (sep == b'.' || sep == b'-')
                && bytes
                    .get(i.saturating_add(1))
                    .is_some_and(u8::is_ascii_digit)
            {
                let m_start = i.saturating_add(1);
                let mut j = m_start;
                while bytes.get(j).is_some_and(u8::is_ascii_digit) {
                    j = j.saturating_add(1);
                }
                if let Some(Ok(m_val)) = name.get(m_start..j).map(str::parse::<u32>)
                    && m_val < 100
                    && (sep == b'.' || (sep == b'-' && j.saturating_sub(m_start) <= 2))
                {
                    minor = m_val;
                    i = j;
                    if bytes.get(i) == Some(&b'.')
                        && bytes
                            .get(i.saturating_add(1))
                            .is_some_and(u8::is_ascii_digit)
                    {
                        let p_start = i.saturating_add(1);
                        let mut k = p_start;
                        while bytes.get(k).is_some_and(u8::is_ascii_digit) {
                            k = k.saturating_add(1);
                        }
                        if let Some(Ok(p_val)) = name.get(p_start..k).map(str::parse::<u32>)
                            && p_val < 100
                        {
                            patch = p_val;
                            i = k;
                        }
                    }
                }
            }
            let tuple = (major, minor, patch);
            if tuple > best {
                best = tuple;
            }
        } else {
            i = i.saturating_add(1);
        }
    }
    best
}

/// Higher score = more flagship tier within the same version generation.
fn tier_rank(id: &str) -> u8 {
    let lower = id.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    if name.contains("astra")
        || name.contains("opus")
        || name.contains("ultra")
        || name.contains("max")
        || name.contains("-pro")
        || name.ends_with("pro")
    {
        5
    } else if name.contains("sol") || name.contains("sonnet") || name.contains("large") {
        4
    } else if name.contains("terra") || name.contains("medium") || name.contains("codex") {
        3
    } else if name.contains("luna") || name.contains("flash") || name.contains("haiku") {
        2
    } else if name.contains("mini") || name.contains("nano") || name.contains("lite") {
        1
    } else {
        3
    }
}

/// Sort models for display in pickers: interactive tool-calling models before non-chat utility
/// models, the provider's chosen `default_model` first when present, then provider-declared
/// `priority` ascending when present, otherwise newest version descending, flagship tier
/// descending, then `id` ascending.
/// Deduplicates by `id` while keeping the highest-ranked entry.
pub fn sort_models_for_display(models: &mut Vec<ModelDescriptor>, default_model: Option<&str>) {
    models.sort_by(|a, b| {
        let a_default = default_model.is_some_and(|d| d == a.id);
        let b_default = default_model.is_some_and(|d| d == b.id);
        b.tool_calling
            .cmp(&a.tool_calling)
            .then_with(|| b_default.cmp(&a_default))
            .then_with(|| match (a.priority, b.priority) {
                (Some(pa), Some(pb)) => pa.cmp(&pb).then_with(|| a.id.cmp(&b.id)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => extract_model_version(&b.id)
                    .cmp(&extract_model_version(&a.id))
                    .then_with(|| tier_rank(&b.id).cmp(&tier_rank(&a.id)))
                    .then_with(|| a.id.cmp(&b.id)),
            })
    });
    let mut seen = std::collections::BTreeSet::new();
    models.retain(|m| seen.insert(m.id.clone()));
}

/// Fill `model`'s capabilities from what its list `entry` says, and from
/// the family table for whatever it leaves unsaid. A person's answer stays.
pub fn apply_listing(model: &mut ModelDescriptor, entry: &Value) {
    let listed = from_listing(entry);
    if model.context_window.is_none() {
        model.context_window = listed.context_window;
    }
    if model.max_output_tokens.is_none() {
        model.max_output_tokens = listed.max_output_tokens;
    }
    if listed.priority.is_some() {
        model.priority = listed.priority;
    }
    if listed.default_reasoning.is_some() {
        model
            .default_reasoning
            .clone_from(&listed.default_reasoning);
    }
    if let Some(supported) = listed.supported_reasoning.clone() {
        model.supported_reasoning = supported;
    }
    apply_family_reasoning_if_missing(model);
    if model.capabilities_set_by_person() {
        return;
    }
    let known = family(&model.id).unwrap_or_default();
    model.vision = listed.vision.or(known.vision).unwrap_or(false);
    model.tool_calling = listed.tool_calling.or(known.tool_calling).unwrap_or(true);
    model.capabilities_from = if listed.says_anything() {
        CapabilitySource::Provider
    } else if known.says_anything() {
        CapabilitySource::Family
    } else {
        CapabilitySource::Unknown
    };
}

/// Fill `model`'s capabilities from the family table alone: a model named
/// by hand. A person's answer stays.
pub fn apply_family(model: &mut ModelDescriptor) {
    apply_listing(model, &Value::Null);
}

/// Take what a fresh list says about a model the person already has,
/// keeping their own answer and their request limits: what a later "Test
/// connection" refreshes.
pub fn refresh(stored: &mut ModelDescriptor, listed: &ModelDescriptor) {
    if stored.context_window.is_none() {
        stored.context_window = listed.context_window;
    }
    if stored.max_output_tokens.is_none() {
        stored.max_output_tokens = listed.max_output_tokens;
    }
    if listed.priority.is_some() {
        stored.priority = listed.priority;
    }
    if listed.default_reasoning.is_some() {
        stored
            .default_reasoning
            .clone_from(&listed.default_reasoning);
    }
    if !listed.supported_reasoning.is_empty() {
        stored
            .supported_reasoning
            .clone_from(&listed.supported_reasoning);
    }
    apply_family_reasoning_if_missing(stored);
    if stored.capabilities_set_by_person() {
        return;
    }
    stored.vision = listed.vision;
    stored.tool_calling = listed.tool_calling;
    stored.capabilities_from = listed.capabilities_from;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listed(id: &str, entry: &Value) -> ModelDescriptor {
        let mut model = ModelDescriptor::new(id);
        apply_listing(&mut model, entry);
        model
    }

    #[test]
    fn openrouter_modalities_and_parameters_decide() {
        let entry = json!({
            "id": "acme/seer",
            "context_length": 131_072,
            "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
            "supported_parameters": ["max_tokens", "tools", "tool_choice"]
        });
        let model = listed("acme/seer", &entry);
        assert!(model.vision && model.tool_calling);
        assert_eq!(model.context_window, Some(131_072));
        assert_eq!(model.capabilities_from, CapabilitySource::Provider);
        // The list outranks the family table: a Claude the list says is
        // text-only and tool-less is that.
        let entry = json!({
            "architecture": {"input_modalities": ["text"]},
            "supported_parameters": ["max_tokens"]
        });
        let model = listed("anthropic/claude-x", &entry);
        assert!(!model.vision && !model.tool_calling);
    }

    #[test]
    fn a_listed_output_limit_becomes_the_models_declared_limit() {
        let openrouter = json!({
            "id": "deepseek/x", "context_length": 131_072,
            "top_provider": {"max_completion_tokens": 32_768}
        });
        let model = listed("deepseek/x", &openrouter);
        assert_eq!(model.max_output_tokens, Some(32_768));
        let gemini =
            json!({"id": "gemini-x", "inputTokenLimit": 1_000_000, "outputTokenLimit": 65_536});
        assert_eq!(listed("gemini-x", &gemini).max_output_tokens, Some(65_536));
        // A list that says nothing leaves it unknown, never guessed.
        assert_eq!(
            listed("house-model-7", &json!({"id": "house-model-7"})).max_output_tokens,
            None
        );
        // A zero is no limit declared, not an answer of no tokens.
        assert_eq!(
            listed("m", &json!({"max_output_tokens": 0})).max_output_tokens,
            None
        );
    }

    /// A model that declared its limit is asked for exactly that; one that
    /// did not is asked for the default, and never for more than its context.
    #[test]
    fn the_output_budget_is_the_declared_limit_else_the_default() {
        let mut model = ModelDescriptor::new("declares");
        assert_eq!(
            model.output_tokens(),
            ModelDescriptor::DEFAULT_OUTPUT_TOKENS
        );
        model.max_output_tokens = Some(8_000);
        assert_eq!(model.output_tokens(), 8_000);
        model.context_window = Some(4_096);
        assert_eq!(model.output_tokens(), 4_096, "never more than the context");
    }

    #[test]
    fn anthropic_and_mistral_capability_objects_decide() {
        let anthropic = json!({
            "id": "claude-x", "max_input_tokens": 200_000,
            "capabilities": {"image_input": {"supported": false}, "tool_use": {"supported": true}}
        });
        let model = listed("claude-x", &anthropic);
        assert!(!model.vision && model.tool_calling);
        assert_eq!(model.context_window, Some(200_000));
        let mistral = json!({
            "id": "pixtral-large", "max_context_length": 128_000,
            "capabilities": {"completion_chat": true, "function_calling": true, "vision": true}
        });
        let model = listed("pixtral-large", &mistral);
        assert!(model.vision && model.tool_calling);
    }

    #[test]
    fn a_list_that_says_nothing_falls_back_to_the_family_table() {
        let model = listed("gpt-4o-mini", &json!({"id": "gpt-4o-mini"}));
        assert!(model.vision && model.tool_calling);
        assert_eq!(model.capabilities_from, CapabilitySource::Family);
        let model = listed("text-embedding-3-small", &json!({}));
        assert!(!model.tool_calling);
        let model = listed("Qwen/Qwen2.5-VL-72B-Instruct", &json!({}));
        assert!(model.vision);
        let model = listed("deepseek-chat", &json!({}));
        assert!(!model.vision && model.tool_calling);
        let unknown = listed("house-model-7", &json!({}));
        assert!(!unknown.vision && unknown.tool_calling);
        assert_eq!(unknown.capabilities_from, CapabilitySource::Unknown);
    }

    #[test]
    fn the_persons_answer_outlasts_every_list() {
        let mut model = ModelDescriptor::new("claude-x");
        model.vision = false;
        model.tool_calling = false;
        model.capabilities_from = CapabilitySource::Person;
        let fresh = listed("claude-x", &json!({}));
        refresh(&mut model, &fresh);
        apply_family(&mut model);
        assert!(!model.vision && !model.tool_calling);
        assert!(model.capabilities_set_by_person());
    }

    #[test]
    fn gemini_lists_embedding_models_as_unable_to_plan() {
        let entry = json!({
            "name": "models/text-embedding-004",
            "inputTokenLimit": 2048,
            "supportedGenerationMethods": ["embedContent"]
        });
        let model = listed("models/text-embedding-004", &entry);
        assert!(!model.tool_calling);
        assert_eq!(model.context_window, Some(2048));
    }

    #[test]
    fn gemini_decision_is_not_a_tool_calling_chat_model() {
        let decision = family("models/gemini-decision-1").expect("decision family");
        assert_eq!(decision.vision, Some(true));
        assert_eq!(decision.tool_calling, Some(false));
        let neon = family("models/gemini-4-neon").expect("gemini family");
        assert_eq!(neon.vision, Some(true));
        assert_eq!(neon.tool_calling, Some(true));
    }
}
