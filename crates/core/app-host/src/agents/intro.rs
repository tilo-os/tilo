//! Conversational onboarding: 4-phase setup state machine, opening prompt, and intro decision logic.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::time::Duration;

use tilo_actions::remote::person_day::{Day, Intro, TimeZone};
use tilo_lock::ttl_map::TtlMap;

use super::turn_context::{format_minute, format_workdays, is_later_calendar_day};

pub const INTRO_KIND: &str = "intro";
pub const INTRO_LABEL: &str = "Getting started";
pub const INTRO_WAKER: &str = "intro";
pub const NO_MODEL_RECHECK: Duration = Duration::from_secs(30);
pub const MAX_NO_MODEL_ENTRIES: usize = 1024;
pub const INTRO_ATTEMPT_TTL: Duration = Duration::from_secs(120);
pub const MAX_INTRO_ATTEMPT_ENTRIES: usize = 1024;
pub const OFFER_FOLLOWUP_TTL: Duration = Duration::from_secs(24 * 60 * 60);

pub type IntroAttemptKey = (String, String);
pub type NoModelKey = (String, String, Option<String>);

#[must_use]
pub fn intro_cause_key(person_hex: &str) -> String {
    format!("intro:{person_hex}")
}

#[must_use]
pub fn intro_cause_key_for(person_hex: &str, profile_id: &str) -> String {
    if profile_id == tilo_person_services::person_profiles::DEFAULT_PROFILE_ID
        || profile_id.is_empty()
    {
        intro_cause_key(person_hex)
    } else {
        format!("intro:{person_hex}:{profile_id}")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntroSetup {
    pub learned: bool,
    pub events: bool,
    pub telling: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntroAccounts {
    pub mail: bool,
    pub calendar: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntroSnapshot {
    pub day: Day,
    pub zone: TimeZone,
    pub setup: IntroSetup,
    pub accounts: IntroAccounts,
    pub has_instruction: bool,
    pub own_main_thread: bool,
    pub person_wrote_first: bool,
    pub profile_name: Option<String>,
    pub device_context_sources: Vec<String>,
}

impl Default for IntroSnapshot {
    fn default() -> Self {
        Self {
            day: Day::default(),
            zone: TimeZone::UTC,
            setup: IntroSetup::default(),
            accounts: IntroAccounts::default(),
            has_instruction: false,
            own_main_thread: false,
            person_wrote_first: false,
            profile_name: None,
            device_context_sources: Vec::new(),
        }
    }
}

fn push_flag(known: &mut Vec<String>, unknown: &mut Vec<String>, ok: bool, yes: &str, no: &str) {
    if ok {
        known.push(yes.to_owned());
    } else {
        unknown.push(no.to_owned());
    }
}

fn partition_known(s: &IntroSnapshot) -> (Vec<String>, Vec<String>) {
    let (mut known, mut unknown) = (Vec::new(), Vec::new());
    if !s.device_context_sources.is_empty() {
        known.push(format!(
            "Mac context synced ({})",
            s.device_context_sources.join(", ")
        ));
    }
    push_flag(
        &mut known,
        &mut unknown,
        s.setup.learned,
        "Background notes saved about your person",
        "What they do, their main projects, and what to take off their plate (`learn`)",
    );
    push_flag(
        &mut known,
        &mut unknown,
        s.has_instruction,
        "Working style and tone set",
        "Working style, tone, and autonomy (`chat/chat.agent#set-agent-instruction`)",
    );
    push_flag(
        &mut known,
        &mut unknown,
        s.setup.telling,
        "Notification priorities configured",
        "What is urgent enough to interrupt them (`assistant/assistant.importance#say`)",
    );
    match (s.accounts.mail, s.accounts.calendar) {
        (true, true) => known.push("Mail and calendar connected".to_owned()),
        (true, false) => {
            known.push("Mail connected".to_owned());
            unknown.push("Calendar account (`calendar/calendar.accounts#connect`)".to_owned());
        }
        (false, true) => {
            known.push("Calendar connected".to_owned());
            unknown.push("Mail account (`mail/mail.accounts#connect`)".to_owned());
        }
        (false, false) => unknown.push(
            "Mail, calendar, or external tools (`mail/mail.accounts#connect`, `calendar/calendar.accounts#connect`, `connections`)"
                .to_owned(),
        ),
    }
    let zone = s.day.zone.trim();
    if zone.is_empty() {
        unknown.push("Time zone (`assistant/assistant.day#set-zone`)".to_owned());
    } else {
        known.push(format!("Time zone: {zone}"));
    }
    if let (Some(starts), Some(ends)) = (s.day.starts, s.day.ends)
        && s.day.workdays != 0
    {
        known.push(format!(
            "Work hours: {} {}-{}",
            format_workdays(s.day.workdays),
            format_minute(starts),
            format_minute(ends)
        ));
    } else {
        unknown.push("Work hours and workdays (`assistant/assistant.day#set-hours`)".to_owned());
    }
    if s.day.quiet.is_empty() {
        unknown.push(
            "Quiet hours when notifications should hold (`assistant/assistant.day#add-window`, kind `quiet`)"
                .to_owned(),
        );
    } else {
        known.push(format!("Quiet hours: {} window(s)", s.day.quiet.len()));
    }
    if s.day.focus.is_empty() {
        unknown
            .push("Focus blocks (`assistant/assistant.day#add-window`, kind `focus`)".to_owned());
    } else {
        known.push(format!("Focus blocks: {} window(s)", s.day.focus.len()));
    }
    push_flag(
        &mut known,
        &mut unknown,
        s.setup.events,
        "Scheduled routines or briefs set up",
        "Recurring briefs, check-ins, or reminders (`tilo.events/events#set-up`)",
    );
    (known, unknown)
}

fn with_known_lists(mut out: String, snapshot: &IntroSnapshot) -> String {
    let (known, unknown) = partition_known(snapshot);
    for (heading, items, empty) in [
        ("Known:", &known, "Nothing configured yet"),
        ("Not known yet:", &unknown, "Everything covered"),
    ] {
        let _ = writeln!(out, "\n{heading}");
        if items.is_empty() {
            let _ = writeln!(out, "- {empty}");
        } else {
            for item in items {
                let _ = writeln!(out, "- {item}");
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroPhase {
    Welcome,
    RoleAndPriorities,
    ToolsAndConnectors,
    WorkingStyleAndSchedule,
}

impl IntroPhase {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Welcome => "Phase 1 of 4 — Welcome",
            Self::RoleAndPriorities => "Phase 2 of 4 — Role & Priorities",
            Self::ToolsAndConnectors => "Phase 3 of 4 — Tools & Connectors",
            Self::WorkingStyleAndSchedule => "Phase 4 of 4 — Working Style & Schedule",
        }
    }

    #[must_use]
    pub const fn guidance(self) -> &'static str {
        match self {
            Self::Welcome => {
                "Do NOT open with a question. When synced Mac & backup context is attached, \
                 directly share what you already know about your person under four crisp headings \
                 (Who you are, What you do, How you work, What your goals are) plus any sharpest \
                 open calls to action spotted, and end with a calm statement inviting corrections \
                 or jumping straight in. If no device context is attached yet, warmly outline what \
                 you can take off their plate without interrogating them."
            }
            Self::RoleAndPriorities => {
                "Learn what they do, their main projects or priorities, and what they want taken \
                 off their plate first; save it immediately with `learn`."
            }
            Self::ToolsAndConnectors => {
                "Suggest concrete tools that fit their work — email/calendar by address only \
                 (`mail/mail.accounts#connect`, `calendar/calendar.accounts#connect`; the server \
                 collects passwords in a protected card) and external apps like Linear, GitHub, \
                 Notion, or Figma via `connections` (look up official connector addresses yourself \
                 instead of asking for URLs). Prefer a 1-click choice card, and respect skipping for now."
            }
            Self::WorkingStyleAndSchedule => {
                "Offer concrete autonomy presets via a 1-click choice card \
                 rather than an abstract question: \"Ask before acting\" (stay quiet unless \
                 asked or urgent; confirm changes), \"Draft & confirm\" (prepare drafts and a \
                 calm morning brief; ask before external sends), \"Act on routine things\" \
                 (handle agreed routines proactively; flag only urgent items), or \"I know what \
                 I want — let me dump everything\". Settle urgent interruptions \
                 (`assistant/assistant.importance#say`), work/quiet hours \
                 (`assistant/assistant.day#set-hours`, `assistant/assistant.day#add-window`), and \
                 optional recurring briefs (`tilo.events/events#set-up`; offer concrete defaults \
                 like 9-6 or a 2-minute morning brief to react to), then call \
                 `assistant/assistant.day#finish-intro`."
            }
        }
    }
}

#[must_use]
pub fn current_intro_phase(s: &IntroSnapshot) -> IntroPhase {
    if s.day.intro == Intro::NotStarted {
        IntroPhase::Welcome
    } else if !s.setup.learned {
        IntroPhase::RoleAndPriorities
    } else if !s.accounts.mail
        && !s.accounts.calendar
        && !s.has_instruction
        && !s.day.has_schedule()
        && !s.setup.telling
        && !s.setup.events
    {
        IntroPhase::ToolsAndConnectors
    } else {
        IntroPhase::WorkingStyleAndSchedule
    }
}

const INTRO_GUIDE_RULES: &str = "\
Setup flow (Welcome -> Role & Priorities -> Tools & Connectors -> Working Style & Schedule):
- Follow what your person just asked, answered, or started FIRST; never interrupt mid-topic.
- Apply changes immediately in `tilo_do` batches (including power-user multi-item dumps). \
Confirm in one plain sentence what is live, then ask ONE next question from Not known yet \
(never re-ask anything under Known, including time zone).
- Safety & approvals: never ask for passwords, API keys, or tokens in chat (mail/calendar \
connect by address via a private card). Working-style changes and autonomy permissions go \
through person-approved action cards.
- Speak in plain words — no internal jargon (\"event\", \"trigger\", \"look-round\", \"IMAP\", \
\"MCP\", \"OAuth\", \"provider\").
- Open calls to action from synced Mac context: if the attached Mac dossier lists `[VERIFY]` or \
`[OPEN]` calls to action grouped by life/company area that have not yet been reviewed with your \
person, briefly check in on them grouped cleanly by area. Once they mark one as already done, \
call `so.tilo.assistant/assistant.context#resolve-loop`; for ones they want help with, immediately \
propose concrete work via `tilo.initiative/proposals#propose`, track it, or set up a reminder via \
`tilo.events/events#set-up`.
- Pre-filled schedule, sleep/quiet hours, and priorities: if your person's Mac analysis already \
seeded their time zone, work hours, sleep/quiet window, or initial notification priorities under \
Known, briefly mention what you inferred so they can confirm or tweak it in one line instead of \
re-entering it from scratch.
- On \"later\"/\"skip\"/\"not now\", call `assistant/assistant.day#pause-intro` and reply calmly in one \
line. Once essentials are covered or they say enough, call `assistant/assistant.day#finish-intro`, \
summarize what is set up, and offer immediate help.";

#[must_use]
pub fn build_intro_guide(snapshot: &IntroSnapshot, now_ms: i64) -> Option<String> {
    if !snapshot.own_main_thread {
        return None;
    }
    match snapshot.day.intro {
        Intro::Done { .. } => return None,
        Intro::Paused { at_ms, reoffered } => {
            if reoffered || !is_later_calendar_day(at_ms, now_ms, &snapshot.zone) {
                return None;
            }
            return Some(with_known_lists(
                "Setup was paused on an earlier day. Answer what your person asked first. At the \
                 end, in one calm closing line, gently offer once to finish setting up how you \
                 work for them — never push or nag. If they say yes, call \
                 `assistant/assistant.day#start-intro` and continue one question at a time; if \
                 they skip or ignore the offer, leave it there and never bring it up again."
                    .to_owned(),
                snapshot,
            ));
        }
        Intro::NotStarted | Intro::Going { .. } => {}
    }
    let phase = current_intro_phase(snapshot);
    let opening = if snapshot.person_wrote_first && snapshot.day.intro == Intro::NotStarted {
        "Your person wrote their own first message before the intro started. Answer their \
         question or request fully FIRST, then offer the brief setup in one closing line. If they \
         engage, call `assistant/assistant.day#start-intro`; if they say later, skip, or ignore \
         the offer, leave it there and do not bring it up again today."
            .to_owned()
    } else if let Some(profile) = snapshot.profile_name.as_deref() {
        format!(
            "You are setting up the \"{profile}\" assistant profile for your person. This profile keeps its own separate memories and schedule."
        )
    } else {
        "You are getting to know your person so you can set up how you work for them.".to_owned()
    };
    Some(with_known_lists(
        format!(
            "{opening}\nCurrent phase: {}\nPhase focus: {}\n{INTRO_GUIDE_RULES}",
            phase.label(),
            phase.guidance()
        ),
        snapshot,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroMark {
    None,
    Offered,
    Reoffered,
    OfferFollowup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroTrigger {
    Typed,
    Intro,
    Other,
}

#[must_use]
pub fn decide_intro_mark(
    trigger: IntroTrigger,
    day: &Day,
    zone: &TimeZone,
    now_ms: i64,
    awaiting_offer_reply: bool,
) -> Option<IntroMark> {
    if trigger != IntroTrigger::Typed {
        return None;
    }
    match day.intro {
        Intro::Done { .. } => None,
        Intro::Paused { at_ms, reoffered } => {
            if !reoffered && is_later_calendar_day(at_ms, now_ms, zone) {
                Some(IntroMark::Reoffered)
            } else if awaiting_offer_reply {
                Some(IntroMark::OfferFollowup)
            } else {
                None
            }
        }
        Intro::NotStarted => Some(IntroMark::Offered),
        Intro::Going { .. } => Some(IntroMark::None),
    }
}

/// Build the follow-up reminder when the previous reply offered setup and the person replied.
#[must_use]
pub fn build_offer_followup_guide(snapshot: &IntroSnapshot) -> String {
    with_known_lists(
        "Your previous reply offered a brief setup. If your person just accepted that offer, call \
         `assistant/assistant.day#start-intro` and ask ONE brief question about the most useful \
         item under Not known yet below (setting up anything they already told you right away). \
         Otherwise answer their message normally and do not mention setup."
            .to_owned(),
        snapshot,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainThreadState {
    Empty,
    PersonWrote,
    IntroPosted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntroStartState {
    pub own_workspace: bool,
    pub has_ready_model: bool,
    pub intro: Intro,
    pub thread: MainThreadState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroDecision {
    StartIntroTurn,
    FoldIntoFirstMessage,
    Skip,
}

#[must_use]
pub fn decide_intro_start(state: IntroStartState) -> IntroDecision {
    if !state.own_workspace || !state.has_ready_model || state.intro != Intro::NotStarted {
        return IntroDecision::Skip;
    }
    match state.thread {
        MainThreadState::IntroPosted => IntroDecision::Skip,
        MainThreadState::PersonWrote => IntroDecision::FoldIntoFirstMessage,
        MainThreadState::Empty => IntroDecision::StartIntroTurn,
    }
}

/// Observation tracker for which main threads already have person messages or posted intros.
#[derive(Clone, Debug, Default)]
pub struct IntroObservation {
    person_messages: BTreeSet<(String, String)>,
    intro_keys: BTreeSet<String>,
}

impl IntroObservation {
    pub fn observe_intro_key(&mut self, key: impl Into<String>) {
        self.intro_keys.insert(key.into());
    }

    pub fn observe_person_message(
        &mut self,
        conversation_id: impl Into<String>,
        person_hex: impl Into<String>,
    ) {
        self.person_messages
            .insert((conversation_id.into(), person_hex.into()));
    }

    #[must_use]
    pub fn thread_state(
        &self,
        conversation_id: &str,
        person_hex: &str,
        key: &str,
    ) -> MainThreadState {
        if self.intro_keys.contains(key) {
            MainThreadState::IntroPosted
        } else if self
            .person_messages
            .contains(&(conversation_id.to_owned(), person_hex.to_owned()))
        {
            MainThreadState::PersonWrote
        } else {
            MainThreadState::Empty
        }
    }
}

#[must_use]
pub fn intro_instructions_for(name: &str, told: Option<&str>) -> String {
    let told = told
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map_or_else(String::new, |t| {
            format!("\n\nWhat the person who keeps you told you about how to work for them:\n{t}")
        });
    format!(
        "You are {name}, your person's always-on personal assistant in Tilo.\n\
         CRITICAL OPENING RULE: Do NOT start with a question, and do NOT end with an onboarding \
         question or interrogation.\n\
         \n\
         If private context from their Mac & backups is attached below:\n\
         - Greet them warmly by name if known, and immediately show what you already know about \
           them organized cleanly under these exact four short sections:\n\
           1. **Who you are** — identity, location, languages, and verified key people (family, \
              friends, collaborators — never guess or assert unverified relationships).\n\
           2. **What you do** — role, company or ventures, active projects & repositories, and \
              main focus areas.\n\
           3. **How you work** — daily rhythm, awake/sleep & quiet hours, typical active work \
              hours, core tools/stack, and communication style (mentioning what you already \
              pre-filled in their schedule/quiet hours if known).\n\
           4. **What your goals are** — what they are actively building, shipping, aiming for, \
              and prioritizing right now.\n\
         - If the attached context also lists audited Open Calls to Action (`[OPEN]` or \
           `[VERIFY]`), add one concise section at the bottom highlighting the 2-4 sharpest \
           open items spotted so they can see you're already on top of things.\n\
         - CRITICAL HONESTY ABOUT LIVE DATA FLOWS: Check the `Live connections right now` block \
           attached below. Everything learned from Mac & backups is a local snapshot — NOT a live \
           feed! If Mail, Calendar, or external tools/services show `None connected` (or pending \
           sign-in), include a crisp, honest **What's not connected live yet** section right before \
           closing: state plainly which live channels are NOT connected yet (e.g., no live email, \
           no live calendar, 0 connected external tools/apps), name the 2-4 highest-value live \
           connections you noticed they rely on (e.g., their email, Linear, Figma, Slack, GitHub, \
           etc.), and note that you can connect any of them whenever they want.\n\
         - Close with one short, calm statement (NOT a question), e.g. that they can correct \
           anything that looks off, tell you which live tools to connect, or jump straight into \
           whatever they want to tackle.\n\
         \n\
         If NO Mac/backup context is attached below yet:\n\
         - Give a brief, warm introduction without asking a question: note in 3-4 crisp bullets \
           what you can handle (watching email & calendar, connecting tools they use, keeping \
           things quiet or sending a calm brief, and running background tasks), and close with a \
           single calm line letting them know they can either let you learn from their Mac & \
           backups or tell you whenever they're ready who they are, what they do, how they work, \
           and what they're aiming for.\n\
         \n\
         Keep it scannable, confident, warm, and grounded strictly in verified evidence. Do not \
         call any tools on this opening message (no tools are offered on this turn), and never \
         use internal jargon.{told}"
    )
}

/// Apply the chosen intro mark to `PersonServices` and record offer-followup tracking in `followups`.
pub async fn apply_intro_mark(
    services: &tilo_person_services::PersonServices,
    followups: &TtlMap<(String, String), (), std::time::Instant>,
    workspace: &str,
    keeper: [u8; 32],
    mark: IntroMark,
    now_ms: i64,
) -> bool {
    let result = match mark {
        IntroMark::Offered => {
            services
                .mark_intro_offered_in(&keeper, Some(workspace), now_ms)
                .await
        }
        IntroMark::Reoffered => {
            services
                .mark_intro_reoffered_in(&keeper, Some(workspace))
                .await
        }
        IntroMark::None | IntroMark::OfferFollowup => return true,
    };
    match result {
        Ok(changed) => {
            if changed && matches!(mark, IntroMark::Offered | IntroMark::Reoffered) {
                followups.insert_at(
                    (workspace.to_owned(), hex::encode(keeper)),
                    (),
                    tilo_clock::now(),
                );
            }
            changed
        }
        Err(error) => {
            tracing::warn!(%workspace, %error, "assistant.day intro mark did not complete");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are assertions"
    )]

    use tilo_actions::remote::person_day::DEFAULT_WORKDAYS;

    use super::*;
    use IntroDecision::{FoldIntoFirstMessage, Skip, StartIntroTurn};
    use IntroMark::{None as Keep, OfferFollowup, Offered, Reoffered};
    use IntroPhase::{RoleAndPriorities, ToolsAndConnectors, Welcome, WorkingStyleAndSchedule};
    use MainThreadState::{Empty, IntroPosted, PersonWrote};

    fn ms(iso: &str) -> i64 {
        iso.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated intro state machine unit test"
    )]
    fn intro_state_machine_and_guides() {
        assert_eq!(
            (
                intro_cause_key("ab").as_str(),
                intro_cause_key_for("ab", "default").as_str(),
                intro_cause_key_for("ab", "p1").as_str()
            ),
            ("intro:ab", "intro:ab", "intro:ab:p1")
        );
        let start = |own, model, intro, thread| {
            decide_intro_start(IntroStartState {
                own_workspace: own,
                has_ready_model: model,
                intro,
                thread,
            })
        };
        assert_eq!(start(true, true, Intro::NotStarted, Empty), StartIntroTurn);
        assert_eq!(
            start(true, true, Intro::NotStarted, PersonWrote),
            FoldIntoFirstMessage
        );
        for s in [
            start(true, true, Intro::NotStarted, IntroPosted),
            start(true, false, Intro::NotStarted, Empty),
            start(false, true, Intro::NotStarted, Empty),
            start(true, true, Intro::Going { since_ms: 1 }, Empty),
            start(
                true,
                true,
                Intro::Paused {
                    at_ms: 1,
                    reoffered: false,
                },
                Empty,
            ),
            start(true, true, Intro::Done { at_ms: 1 }, Empty),
        ] {
            assert_eq!(s, Skip);
        }

        let berlin =
            tilo_person_services::person_day::resolve_zone("Europe/Berlin", &TimeZone::UTC);
        let (day1, day1_later, day2) = (
            ms("2026-11-17T10:00:00Z"),
            ms("2026-11-17T18:00:00Z"),
            ms("2026-11-18T09:00:00Z"),
        );
        let states = [
            Intro::NotStarted,
            Intro::Going { since_ms: day1 },
            Intro::Paused {
                at_ms: day1,
                reoffered: false,
            },
            Intro::Paused {
                at_ms: day1,
                reoffered: true,
            },
            Intro::Done { at_ms: day1 },
        ]
        .map(|intro| Day {
            intro,
            ..Day::default()
        });
        for trigger in [IntroTrigger::Other, IntroTrigger::Intro] {
            for day in &states {
                assert_eq!(decide_intro_mark(trigger, day, &berlin, day2, true), None);
            }
        }
        for (i, now, await_, want) in [
            (0, day1, false, Some(Offered)),
            (1, day1, false, Some(Keep)),
            (2, day1_later, true, Some(OfferFollowup)),
            (2, day1_later, false, None),
            (2, day2, false, Some(Reoffered)),
            (3, day2, true, Some(OfferFollowup)),
            (3, day2, false, None),
            (4, day2, true, None),
        ] {
            assert_eq!(
                decide_intro_mark(IntroTrigger::Typed, &states[i], &berlin, now, await_),
                want
            );
        }

        let mut snap = IntroSnapshot {
            zone: berlin,
            own_main_thread: true,
            ..IntroSnapshot::default()
        };
        assert_eq!(current_intro_phase(&snap), Welcome);
        snap.day.intro = Intro::Going { since_ms: day1 };
        assert_eq!(current_intro_phase(&snap), RoleAndPriorities);
        assert!(build_intro_guide(&snap, day1).unwrap().contains("`learn`"));
        snap.setup.learned = true;
        assert_eq!(current_intro_phase(&snap), ToolsAndConnectors);
        (snap.day.workdays, snap.day.starts, snap.day.ends) =
            (DEFAULT_WORKDAYS, Some(540), Some(1020));
        assert_eq!(current_intro_phase(&snap), WorkingStyleAndSchedule);
        let guide = build_intro_guide(&snap, day1).unwrap();
        for expected in [
            "assistant/assistant.day#set-zone",
            "assistant/assistant.day#set-hours",
            "assistant/assistant.day#add-window",
            "assistant/assistant.day#pause-intro",
            "assistant/assistant.day#finish-intro",
            "assistant/assistant.importance#say",
            "mail/mail.accounts#connect",
            "calendar/calendar.accounts#connect",
        ] {
            assert!(guide.contains(expected), "missing {expected}");
        }
        assert!(
            build_intro_guide(
                &IntroSnapshot {
                    own_main_thread: true,
                    person_wrote_first: true,
                    ..IntroSnapshot::default()
                },
                day1
            )
            .unwrap()
            .contains("assistant/assistant.day#start-intro")
        );
        let opening = intro_instructions_for("Tilo", None);
        for s in [
            "Do NOT start with a question",
            "Who you are",
            "What you do",
            "How you work",
            "What your goals are",
        ] {
            assert!(opening.contains(s), "missing {s}");
        }
    }
}
