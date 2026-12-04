//! Catalogue rows for `so.tilo.assistant / assistant.knowledge`.

use tilo_actions::ActionKind::{Read, Undoable};
use tilo_actions::ParamType::{Array, Boolean, Integer, Object, Text};
use tilo_actions::remote::{CatalogueRow, person_knowledge};
use tilo_workspace_service::workspaces::actions::Publisher;

use super::follows::{VerbSpec, opt, req, verb_rows};

pub(super) const KNOWLEDGE: Publisher = Publisher {
    provider: person_knowledge::PROVIDER,
    kind: person_knowledge::RESOURCE,
};

const AGENT_VERBS: [VerbSpec; 11] = [
    (
        person_knowledge::STATUS,
        "Read counts of glossary concepts, mastered entities, active/superseded bi-temporal claims, open contradictions, and the Markdown folder path.",
        Read,
        &[],
    ),
    (
        person_knowledge::RECALL,
        "Fast BM25 + alias + 1-2-hop typed knowledge graph recall returning a token-budgeted executive dossier (glossary definitions, mastered entities, active or asOf historical claims, subtext/tensions, and ripple impacts).",
        Read,
        &[
            req(
                "query",
                Text,
                "Entity name, alias, concept term, or topic to recall.",
            ),
            opt(
                "maxBytes",
                Integer,
                "Max bytes for the rendered dossier (default 4096, max 32768).",
            ),
            opt(
                "asOf",
                Text,
                "Optional bi-temporal point-in-time date (`YYYY-MM-DD`).",
            ),
            opt(
                "hops",
                Integer,
                "Graph neighborhood hops to include (0..2, default 1).",
            ),
            opt(
                "sphere",
                Text,
                "Optional sphere filter: primary-company, secondary-entity, personal, family, external, general.",
            ),
            opt(
                "kind",
                Text,
                "Optional entity kind filter: company, person, project, system, deal, account, team, workflow, goal, topic, document.",
            ),
            opt(
                "includeSuperseded",
                Boolean,
                "Include superseded historical claims (default false).",
            ),
            opt(
                "includeSubtext",
                Boolean,
                "Include subtext claims and open tensions (default true).",
            ),
        ],
    ),
    (
        person_knowledge::GRAPH,
        "Inspect the typed 1-2-hop neighborhood, active or historical edges, contradictions, and downstream ripple impacts centered on a mastered entity.",
        Read,
        &[
            req("entity", Text, "Entity id, slug, canonicalName, or alias."),
            opt("hops", Integer, "Neighborhood depth (1 or 2, default 1)."),
            opt(
                "asOf",
                Text,
                "Optional historical point-in-time date (`YYYY-MM-DD`).",
            ),
            opt(
                "includeSuperseded",
                Boolean,
                "Include superseded historical edges (default false).",
            ),
            opt(
                "includeSubtext",
                Boolean,
                "Include subtext edges (default true).",
            ),
        ],
    ),
    (
        person_knowledge::READ_BETWEEN_LINES,
        "Run the deterministic zero-LLM detector for Say-vs-Do tensions, repeated target slips, silent dependencies, open authority conflicts, competing source claims, and 1-hop downstream ripple impacts.",
        Read,
        &[
            opt(
                "entity",
                Text,
                "Optional entity id, canonicalName, or alias to scope to.",
            ),
            opt("sphere", Text, "Optional sphere filter."),
            opt(
                "includeResolved",
                Boolean,
                "Include previously resolved contradictions (default false).",
            ),
        ],
    ),
    (
        person_knowledge::DEFINE_CONCEPT,
        "Create or update a controlled SKOS glossary concept with a real definition, aliases, scope note, hierarchy, and mandatory sourceRef.",
        Undoable,
        &[
            req("prefLabel", Text, "Canonical concept term (e.g. `EBITDA`)."),
            req(
                "definition",
                Text,
                "Actual concise definition of what this term means here.",
            ),
            req(
                "sourceRef",
                Text,
                "Mandatory raw provenance pointer (e.g. `doc:q4-board-deck` or `[src:mail-004]`).",
            ),
            opt(
                "scopeNote",
                Text,
                "Usage rules, exclusions, or calculation boundary.",
            ),
            opt(
                "altLabels",
                Array,
                "Optional array of aliases/abbreviations (e.g. `[\"Adj. EBITDA\"]`).",
            ),
            opt(
                "sphere",
                Text,
                "Sphere: primary-company, secondary-entity, personal, family, external, general.",
            ),
            opt(
                "broader",
                Array,
                "Optional array of broader concept labels.",
            ),
            opt(
                "narrower",
                Array,
                "Optional array of narrower concept labels.",
            ),
            opt(
                "related",
                Array,
                "Optional array of related concept labels.",
            ),
            opt("excerpt", Text, "Optional verbatim source excerpt."),
        ],
    ),
    (
        person_knowledge::UPSERT_ENTITY,
        "Master a company, person, project, system, deal, account, team, workflow, goal, topic, or document with alias deduplication and mandatory sourceRef.",
        Undoable,
        &[
            req(
                "canonicalName",
                Text,
                "Canonical mastered name of the entity.",
            ),
            req(
                "kind",
                Text,
                "Controlled kind: company, person, project, system, deal, account, team, workflow, goal, topic, document.",
            ),
            req("sourceRef", Text, "Mandatory raw provenance pointer."),
            opt(
                "sphere",
                Text,
                "Sphere: primary-company, secondary-entity, personal, family, external, general.",
            ),
            opt(
                "aliases",
                Array,
                "Optional array of aliases, handles, or abbreviations.",
            ),
            opt("summary", Text, "Short factual summary."),
            opt("status", Text, "Current status label."),
            opt(
                "attributes",
                Object,
                "Optional object of key/value attributes.",
            ),
        ],
    ),
    (
        person_knowledge::MERGE_ENTITIES,
        "Atomically merge a duplicate entity (`fromId`) into the canonical entity (`intoId`), preserving aliases, rewiring all claims and contradictions, and removing the duplicate Markdown file.",
        Undoable,
        &[
            req(
                "fromId",
                Text,
                "Duplicate entity id, slug, or name to retire.",
            ),
            req(
                "intoId",
                Text,
                "Canonical surviving entity id, slug, or name.",
            ),
            opt(
                "reason",
                Text,
                "Short audit note explaining why they are the same entity.",
            ),
        ],
    ),
    (
        person_knowledge::ASSERT_CLAIM,
        "Assert a reified bi-temporal claim on a mastered entity with controlled predicate, O(1) slotKey replacement, mandatory sourceRef, authority protection, and automatic tension/ripple detection.",
        Undoable,
        &[
            req(
                "subject",
                Text,
                "Subject entity id, canonicalName, or alias.",
            ),
            req(
                "predicate",
                Text,
                "Controlled snake_case predicate (e.g. `status_is`, `owns`, `blocked_by`, `targets`, `depends_on`, `trajectory_is`).",
            ),
            req("sourceRef", Text, "Mandatory raw provenance pointer."),
            opt(
                "objectEntity",
                Text,
                "Target entity id, canonicalName, or alias for entity-to-entity edges.",
            ),
            opt(
                "objectLiteral",
                Text,
                "Literal value for scalar claims or descriptive annotation.",
            ),
            opt(
                "slotKey",
                Text,
                "Deterministic replacement slot key (defaults to `default` for single-valued predicates).",
            ),
            opt("explanation", Text, "Short evidence explanation."),
            opt("epistemic", Text, "`observed` (default) or `subtext`."),
            opt("confidence", Text, "`high`, `medium` (default), or `low`."),
            opt(
                "blindSpots",
                Text,
                "Explicit blind spots or missing verification.",
            ),
            opt("excerpt", Text, "Optional verbatim source excerpt."),
            opt(
                "validFrom",
                Text,
                "Effective start date (`YYYY-MM-DD`, defaults to today).",
            ),
        ],
    ),
    (
        person_knowledge::SUPERSEDE_CLAIM,
        "Close an active claim with `validTo` (and optionally replace it with a newer claim) while preserving full bi-temporal history.",
        Undoable,
        &[
            req("claimId", Text, "ID of the claim to supersede (`clm-...`)."),
            opt(
                "validTo",
                Text,
                "End date (`YYYY-MM-DD`, defaults to today).",
            ),
            opt("reason", Text, "Why the claim was superseded."),
            opt(
                "replacement",
                Object,
                "Optional AssertClaimRequest object to replace it atomically.",
            ),
        ],
    ),
    (
        person_knowledge::INGEST_UPDATE,
        "Atomically ingest a post-meeting, post-ticket, email, chat, or document batch delta (concepts, entities, supersessions, claims), running tension/ripple detection and dirty-only Markdown writes.",
        Undoable,
        &[
            req("title", Text, "Short title of the event or update."),
            req(
                "sourceRef",
                Text,
                "Mandatory raw provenance pointer for the event.",
            ),
            opt(
                "kind",
                Text,
                "`meeting`, `ticket`, `email`, `chat`, `document`, `distillation`, or `sync`.",
            ),
            opt("summary", Text, "Brief summary of what changed."),
            opt(
                "atDate",
                Text,
                "Event date (`YYYY-MM-DD`, defaults to today).",
            ),
            opt(
                "concepts",
                Array,
                "Optional array of DefineConceptRequest objects.",
            ),
            opt(
                "entities",
                Array,
                "Optional array of UpsertEntityRequest objects.",
            ),
            opt(
                "supersede",
                Array,
                "Optional array of SupersedeClaimRequest objects.",
            ),
            opt(
                "claims",
                Array,
                "Optional array of AssertClaimRequest objects.",
            ),
        ],
    ),
    (
        person_knowledge::SYNC_DISK,
        "Scan the knowledge Markdown folder for human hand-edits in glossary/ and entities/ and promote them into the graph at Person authority.",
        Undoable,
        &[opt(
            "rebuildMarkdown",
            Boolean,
            "Force rewriting all Markdown files after syncing human edits (default false).",
        )],
    ),
];

pub(crate) fn agent_rows(own: bool) -> Vec<CatalogueRow> {
    if own {
        verb_rows(
            &AGENT_VERBS,
            KNOWLEDGE,
            person_knowledge::RESOURCE,
            "Knowledge graph",
        )
    } else {
        Vec::new()
    }
}
