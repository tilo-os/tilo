//! What each kind of question a program asks shows the person, as an asked record's facts, and
//! how their answer reaches the program again.
//!
//! The words are the person's, in their language, read from the catalogue the questions were
//! always worded from. What a program said itself (polkit's message, an app's reason, a
//! network's name) is shown as it said it, never as our words.

use crate::i18n::{t, words};
use serde_json::Value;
use tilo_action_types::Lifetime;
use tilo_actions::remote::asked::{
    AskedBy, AskedFacts, Fact, FileType, FilesAsked, FilesMode, Take,
};
use tilo_bluetooth_agent::{Method as PairingMethod, PairingDetails};
use tilo_network_secret_agent::questions::{
    CANNOT_JOIN_KIND, CannotJoinDetails, FieldRule, KIND as NETWORK_KIND, SecretsDetails,
    SimUnlockStep, Text as Words,
};
use tilo_polkit_agent::questions::{AuthenticateDetails, Notice};
use tilo_portal::account::AccountQuestion;
use tilo_portal::app_chooser::AppChooserQuestion;
use tilo_portal::background::{ACTIVE, BACKGROUND, BackgroundQuestion, RUNNING};
use tilo_portal::consent::AccessQuestion;
use tilo_portal::dynamic_launcher::LauncherQuestion;
use tilo_portal::email::EmailQuestion;
use tilo_portal::file_chooser::FileChooserQuestion;
use tilo_portal::global_shortcuts::{BIND_AS_PROPOSED, ShortcutsQuestion};
use tilo_portal::print::PrintQuestion;
use tilo_portal::screencast::{OfferedSource, ShareQuestion};
use tilo_portal::screenshot::ScreenshotQuestion;
use tilo_portal::streams::SourceKind;
use tilo_portal::trigger::Trigger;
use tilo_portal::usb::UsbQuestion;
use tilo_portal::wallpaper::WallpaperQuestion;
use tilo_service::{Answer, Question};
use zeroize::Zeroizing;

use crate::app_names::claimant;

/// What the person answered, as the dispatch hands it back with their approve: the choice, the
/// rows, the files, and what they typed, which lives in memory only.
#[derive(Default)]
pub(crate) struct Answered {
    pub choice: Option<usize>,
    pub chosen: Vec<usize>,
    pub files: Vec<String>,
    pub typed: Vec<Zeroizing<String>>,
}

/// A question as the person is asked it: what its record shows, what an answer to it means, and
/// the allowance it leaves when the person allows it beyond this session.
pub(crate) struct Raised {
    pub facts: AskedFacts,
    pub reply: Reply,
    pub grant: Option<Grant>,
}

/// What a program's question becomes for the person.
pub(crate) enum Put {
    /// A question they answer.
    Ask(Box<Raised>),
    /// Something they only read, which they may stop the program from: a code to type on another
    /// device.
    Shown(Shown),
}

/// What a notice shows for a question that asks nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub from: String,
    pub title: String,
    pub body: String,
    /// What stopping the program is called.
    pub stop: String,
}

/// An allowance a question leaves once the person allows it beyond this session: what the notice
/// that offers to take it back names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    pub app_id: String,
    pub app_label: String,
    /// What the notice words it as.
    pub capability: String,
    /// The device it is kept under, by [`tilo_capabilities::DeviceCap::name`].
    pub device: String,
}

impl Grant {
    /// Whether the answer that picked `choice` leaves this allowance: one that outlasts the
    /// session.
    pub(crate) fn kept_by(choice: usize) -> bool {
        Lifetime::chosen(choice, tilo_clock::unix_now_ms()).is_some_and(Lifetime::is_durable)
    }

    /// What the notice says was allowed.
    pub(crate) fn words(&self) -> (String, String) {
        (
            t("portal-allowed-title"),
            words(
                "portal-allowed-detail",
                &[("app", &self.app_label), ("what", &what(&self.capability))],
            ),
        )
    }
}

/// What an approve answers the program with.
pub(crate) enum Reply {
    /// Approving is the answer: the question asks nothing else.
    Confirm,
    /// The picked choice, answered as the number it stands for.
    Choose(Vec<usize>),
    /// The picked rows, named as the question names them.
    Rows(Vec<String>),
    /// One picked row, named as the question names it.
    Pick(Vec<String>),
    /// The rows are shortcut bindings: each take records one chord.
    Bind(Vec<Binding>),
    /// A launcher's name (the first take, where it may be edited) and icon (the choice).
    Launcher { name: bool, icons: usize },
    /// Approving agrees, as choice 0.
    Agree,
    /// What was typed into the one take, agreeing with it.
    Entry,
    /// A fingerprint typed into the one take, which must be this certificate digest's.
    Fingerprint(String),
    /// A password for an identity: the choice picks it by its place in `order`, else the one
    /// asked for, which stands first.
    Password { order: Vec<usize> },
    /// A network's secrets, one take each; the second choice keeps them on this device.
    Secrets { remember: bool },
    /// A SIM's PUK and its new PIN typed twice, which must agree.
    Puk,
    /// The files or the place chosen.
    Files,
}

/// One row of a global-shortcut question.
pub(crate) struct Binding {
    id: String,
    /// The chord the app proposed.
    proposed: Option<String>,
}

/// Why an answer reached nothing: what the next asking of the same question says at its fields.
pub(crate) type Retry = String;

/// The next take of what the program asked, or nothing where the person typed none.
fn first(typed: &mut Vec<Zeroizing<String>>) -> Zeroizing<String> {
    if typed.is_empty() {
        Zeroizing::new(String::new())
    } else {
        typed.remove(0)
    }
}

/// A launcher's answer: its name from the first take where it may be edited, and its icon from
/// the choice.
fn launcher_answer(
    name: bool,
    icons: usize,
    choice: Option<usize>,
    typed: &mut Vec<Zeroizing<String>>,
) -> Result<Answer, Retry> {
    let mut values = Vec::new();
    if name {
        let typed = first(typed);
        if !valid_name(&typed) {
            return Err(t("portal-launcher-bad-name"));
        }
        values.push(typed);
    }
    Ok(Answer {
        choice: (icons > 0).then(|| choice.unwrap_or(0)),
        values,
        ..Answer::default()
    })
}

/// What was typed into the one take, agreeing with it.
fn entry_answer(typed: &mut Vec<Zeroizing<String>>) -> Result<Answer, Retry> {
    let typed = first(typed);
    if typed.trim().is_empty() {
        return Err(t("portal-secret-incomplete"));
    }
    Ok(Answer {
        choice: Some(0),
        values: vec![Zeroizing::new(typed.trim().to_owned())],
        ..Answer::default()
    })
}

impl Reply {
    /// The program's answer from the person's.
    pub(crate) fn answer(&self, answered: Answered) -> Result<Answer, Retry> {
        let Answered {
            choice,
            chosen,
            files,
            mut typed,
        } = answered;
        Ok(match self {
            Self::Confirm => Answer::default(),
            Self::Agree => Answer {
                choice: Some(0),
                ..Answer::default()
            },
            Self::Choose(choices) => Answer {
                choice: Some(
                    *choice
                        .and_then(|picked| choices.get(picked))
                        .ok_or_else(|| t("agent-ask-pick"))?,
                ),
                ..Answer::default()
            },
            Self::Pick(names) => Answer {
                uris: vec![
                    choice
                        .and_then(|picked| names.get(picked))
                        .cloned()
                        .ok_or_else(|| t("agent-ask-pick"))?,
                ],
                ..Answer::default()
            },
            Self::Rows(names) => Answer {
                uris: chosen
                    .iter()
                    .filter_map(|row| names.get(*row).cloned())
                    .collect(),
                ..Answer::default()
            },
            Self::Bind(bindings) => bindings_answer(bindings, &typed),
            Self::Launcher { name, icons } => launcher_answer(*name, *icons, choice, &mut typed)?,
            Self::Entry => entry_answer(&mut typed)?,
            Self::Fingerprint(certificate) => {
                if !first(&mut typed).trim().eq_ignore_ascii_case(certificate) {
                    return Err(crate::i18n::t("airdrop-error-verification"));
                }
                Answer {
                    values: vec![Zeroizing::new(certificate.clone())],
                    ..Answer::default()
                }
            }
            Self::Password { order } => Answer {
                choice: order.get(choice.unwrap_or(0)).copied(),
                values: vec![first(&mut typed)],
                ..Answer::default()
            },
            Self::Secrets { remember } => Answer {
                remember: *remember && choice == Some(1),
                values: typed,
                ..Answer::default()
            },
            Self::Puk => {
                let [puk, pin, again] = <[Zeroizing<String>; 3]>::try_from(typed)
                    .map_err(|_| t("portal-secret-required"))?;
                if *pin != *again {
                    return Err(t("portal-sim-pins-differ"));
                }
                Answer {
                    values: vec![puk, pin],
                    ..Answer::default()
                }
            }
            // The picker hands back paths on this device; a program is answered with their URIs.
            Self::Files => Answer {
                uris: files
                    .into_iter()
                    .map(|file| match url::Url::from_file_path(&file) {
                        Ok(uri) => uri.to_string(),
                        Err(()) => file,
                    })
                    .collect(),
                ..Answer::default()
            },
        })
    }
}

/// Whether `name` may name a launcher.
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.trim() == name
        && name.len() <= 255
        && !name.chars().any(char::is_control)
}

/// The bindings the chords `typed`, one per row, answer with.
fn bindings_answer(bindings: &[Binding], typed: &[Zeroizing<String>]) -> Answer {
    let chords: Vec<Option<&str>> = bindings
        .iter()
        .enumerate()
        .map(|(row, _)| {
            typed
                .get(row)
                .map(|chord| chord.as_str())
                .filter(|chord| !chord.is_empty())
        })
        .collect();
    if bindings
        .iter()
        .zip(&chords)
        .all(|(binding, chord)| binding.proposed.as_deref() == *chord)
    {
        return Answer {
            choice: Some(BIND_AS_PROPOSED),
            ..Answer::default()
        };
    }
    Answer {
        uris: bindings
            .iter()
            .zip(chords)
            .filter_map(|(binding, chord)| {
                let chord = chord?;
                Some(if binding.proposed.as_deref() == Some(chord) {
                    binding.id.clone()
                } else {
                    format!("{}={chord}", binding.id)
                })
            })
            .collect(),
        ..Answer::default()
    }
}

/// What `question` shows the person and what its answer means, `retry` saying why the last
/// answer to it reached nothing; `None` for a kind nobody asks a person.
pub(crate) fn put(
    question: &Question,
    retry: Option<Retry>,
    workspace: Option<&str>,
) -> Option<Put> {
    if question.kind == tilo_bluetooth_agent::KIND
        && let Some(shown) = code_on_show(question.details.clone())
    {
        return Some(Put::Shown(shown));
    }
    let who = who(question);
    let details = question.details.clone();
    let by = AskedBy::Program {
        name: who.clone(),
        app_id: question.app_id.clone(),
    };
    let (mut facts, reply) = match question.kind.as_str() {
        tilo_portal::consent::ACCESS_QUESTION => access(&who, details)?,
        tilo_portal::account::ACCOUNT_QUESTION => account(&who, details)?,
        tilo_portal::email::EMAIL_QUESTION => email(&who, details)?,
        tilo_portal::background::BACKGROUND_QUESTION => background(&who, details)?,
        tilo_portal::wallpaper::WALLPAPER_QUESTION => wallpaper(&who, details)?,
        tilo_portal::print::PRINT_QUESTION => printing(&who, details)?,
        tilo_portal::screenshot::SCREENSHOT_QUESTION => screenshot(&who, details)?,
        tilo_portal::usb::USB_QUESTION => usb(&who, details)?,
        tilo_portal::app_chooser::APP_CHOOSER_QUESTION => app_chooser(&who, details)?,
        tilo_portal::dynamic_launcher::LAUNCHER_QUESTION => launcher(&who, details)?,
        tilo_portal::global_shortcuts::SHORTCUTS_QUESTION => shortcuts(&who, details)?,
        tilo_portal::screencast::SCREENCAST_QUESTION => share(&who, details, false)?,
        tilo_portal::remote_desktop::REMOTE_DESKTOP_QUESTION => share(&who, details, true)?,
        tilo_portal::file_chooser::FILE_CHOOSER_QUESTION => files(&who, details, workspace)?,
        tilo_polkit_agent::questions::KIND => authentication(details)?,
        NETWORK_KIND => network_secrets(details)?,
        CANNOT_JOIN_KIND => cannot_join(details)?,
        tilo_bluetooth_agent::KIND => pairing(details)?,
        #[cfg(target_os = "linux")]
        crate::app_socket::PROGRAM_KIND => program(&who, details)?,
        crate::network_reach::KIND => reach(&who, details)?,
        crate::native_part::KIND => native_part(&who),
        #[cfg(target_os = "linux")]
        crate::workspace_delete::KIND => delete_workspace(details)?,
        #[cfg(target_os = "linux")]
        crate::tethering::KIND => share_connection(details)?,
        #[cfg(target_os = "linux")]
        crate::remote_use::KIND => remote_use(details)?,
        #[cfg(target_os = "linux")]
        crate::call_move::KIND => take_call(details)?,
        #[cfg(target_os = "linux")]
        crate::record_offers::KIND => take_offered(details)?,
        #[cfg(target_os = "linux")]
        crate::continuity::MEDIA_KIND => continue_media(details)?,
        #[cfg(target_os = "linux")]
        crate::app_sheets::ADD_KIND => add_app(details)?,
        #[cfg(target_os = "linux")]
        crate::app_sheets::UNINSTALL_KIND => uninstall(details)?,
        #[cfg(target_os = "linux")]
        tilo_app_host::nearby_send::VERIFY_QUESTION => receiver(details)?,
        _ => return None,
    };
    if matches!(facts.by, AskedBy::Program { .. }) || facts.by == AskedBy::default() {
        facts.by = by;
    }
    // A question that names nothing it does says its yes: the record is read out by that word, and
    // the person's answer is the plain permission the portal gives ("Allow"), never the call's own
    // action, which is `answer` for every program's question.
    if matches!(reply, Reply::Confirm) && facts.verb.is_empty() {
        facts.verb = t("portal-allow");
    }
    if retry.is_some() {
        facts.retry = retry;
    }
    Some(Put::Ask(Box::new(Raised {
        facts,
        reply,
        grant: grant_of(question),
    })))
}

/// The allowance `question` leaves when the person may keep their answer.
fn grant_of(question: &Question) -> Option<Grant> {
    if question.kind != tilo_portal::consent::ACCESS_QUESTION {
        return None;
    }
    let asked: AccessQuestion = serde_json::from_value(question.details.clone()).ok()?;
    let device = question
        .details
        .get(tilo_portal::consent::DEVICE_DETAIL)
        .and_then(Value::as_str)?
        .to_owned();
    asked.may_remember.then(|| Grant {
        app_id: question.app_id.clone().unwrap_or_default(),
        app_label: who(question),
        capability: asked.capability.clone(),
        device,
    })
}

/// Who asks, as the person reads it: the app's own name where this device knows the app, else the
/// name it gave.
fn who(question: &Question) -> String {
    match &question.app_id {
        Some(app_id) => claimant(app_id),
        None => question.label.clone(),
    }
}

/// A question that asks to allow what `words` says, `detail` beneath it.
fn asking(words: String, detail: Option<String>) -> AskedFacts {
    AskedFacts {
        words,
        facts: detail.into_iter().map(line).collect(),
        ..AskedFacts::default()
    }
}

/// A line the question shows under its words, with no label of its own.
fn line(value: String) -> Fact {
    Fact {
        label: String::new(),
        value,
    }
}

fn fact(label: String, value: String) -> Fact {
    Fact { label, value }
}

/// A field the person types into.
fn take(label: String, secret: bool) -> Take {
    Take {
        label,
        secret,
        shown: !secret,
        initial: None,
        chord: false,
    }
}

type Kind = Option<(AskedFacts, Reply)>;

/// The durations a permission question offers, read from the one list every prompt offers
/// ([`Lifetime::offered`]), as its choices. A question of buttons has no time to pick, so it
/// leaves out the timed one; one that outlasts the session is offered only where the answer may
/// be kept: the portal's own allowance, never a grant of the workspace's.
fn durations(may_keep: bool) -> (Vec<String>, Reply) {
    let (labels, choices) = Lifetime::offered(tilo_clock::unix_now_ms())
        .into_iter()
        .enumerate()
        .filter(|(_, lifetime)| !matches!(lifetime, Lifetime::Until(_)))
        .filter(|(_, lifetime)| may_keep || !lifetime.is_durable())
        .map(|(choice, lifetime)| (t(&format!("portal-allow-{}", lifetime.key())), choice))
        .unzip();
    (labels, Reply::Choose(choices))
}

/// The access question: what `capability` asks for, in the person's words, or in the app's own
/// where it worded a generic access question itself.
fn access(who: &str, details: Value) -> Kind {
    let asked: AccessQuestion = serde_json::from_value(details).ok()?;
    let mut facts = if let Some(text) = &asked.text {
        let mut facts = asking(text.title.clone(), None);
        facts.facts = [&text.subtitle, &text.body]
            .into_iter()
            .filter(|said| !said.is_empty())
            .cloned()
            .map(line)
            .collect();
        facts
    } else {
        let what = what(&asked.capability);
        asking(
            words("portal-access-title", &[("app", who), ("what", &what)]),
            Some(
                asked
                    .reason
                    .clone()
                    .unwrap_or_else(|| t("portal-access-detail")),
            ),
        )
    };
    let (choices, reply) = durations(asked.may_remember);
    facts.choices = choices;
    Some((facts, reply))
}

/// What `capability` is, in the person's words.
fn what(capability: &str) -> String {
    match capability {
        "screenshot" | "screencast" | "remote-desktop" | "camera" | "microphone" | "speaker"
        | "location" | "print" | "usb" | "input-capture" | "global-shortcuts" | "notification"
        | "secret" | "host-shell" => t(&format!("portal-access-{capability}")),
        _ => words("portal-access-generic", &[("capability", capability)]),
    }
}

/// A package that carries a native part, before it first starts it on this device: what running it
/// gives the package, and for how long.
fn native_part(who: &str) -> (AskedFacts, Reply) {
    let mut facts = asking(
        words("native-part-title", &[("app", who)]),
        Some(t("native-part-process")),
    );
    facts.facts.extend(
        ["native-part-gpu", "native-part-revoke"]
            .into_iter()
            .map(|key| line(t(key))),
    );
    let (choices, reply) = durations(true);
    facts.choices = choices;
    (facts, reply)
}

/// An app the person installed, before it first starts in a workspace: whether it may reach what
/// its manifest declares.
fn reach(who: &str, details: Value) -> Kind {
    let asked: crate::network_reach::ReachQuestion = serde_json::from_value(details).ok()?;
    let any = asked.hosts.iter().any(|host| host == "*");
    let calls_only = asked.calls && asked.hosts.is_empty();
    let mut facts = asking(
        words(
            "portal-access-title",
            &[("app", who), ("what", &t("portal-access-network"))],
        ),
        Some(if any {
            // The manifest declares any host, and what the answer grants is any host: say so in
            // the app's own name.
            words("portal-network-any", &[("app", who)])
        } else if calls_only {
            // Nothing is a site here: the one line is the call itself.
            t("portal-network-calls")
        } else {
            words("portal-network-hosts", &[("app", who)])
        }),
    );
    if !any {
        let site = t("portal-network-site");
        facts.facts.extend(asked.hosts.into_iter().map(|host| {
            // `*.domain` is every name under it, shown as the reach it is rather than as a glob
            // a person has to decode.
            let shown = match host.strip_prefix("*.") {
                Some(domain) => words("portal-network-site-domain", &[("domain", domain)]),
                None => host,
            };
            fact(site.clone(), shown)
        }));
        if asked.calls && !calls_only {
            facts.facts.push(line(t("portal-network-calls")));
        }
    }
    // The launch question's yes is the plain permission, named where the record is made: the
    // person's answer never reads as the call's own `answer`.
    facts.verb = t("portal-allow");
    Some((facts, Reply::Confirm))
}

/// Deleting one of the person's own workspaces, which takes everything in it from every device
/// that has it: Undo cannot bring it back, so the yes is the destructive answer and declining it,
/// the answer under the keyboard, keeps the workspace.
#[cfg(target_os = "linux")]
fn delete_workspace(details: Value) -> Kind {
    let asked: crate::workspace_delete::DeleteQuestion = serde_json::from_value(details).ok()?;
    let name = [("name", tilo_ui_base::i18n::ArgValue::Text(asked.name))];
    let mut facts = asking(
        crate::i18n::t_args("workspace-delete-title", &name),
        Some(crate::i18n::t("workspace-delete-body")),
    );
    facts.destructive = true;
    facts.verb = crate::i18n::t("workspace-delete-confirm");
    facts.decline = Some(crate::i18n::t("workspace-delete-keep"));
    facts.by = desktop();
    Some((facts, Reply::Confirm))
}

/// "Share this phone's connection with Ada's laptop?": another of the person's devices asks to use
/// this one's connection for a while, over a hotspot this device starts on their yes.
#[cfg(target_os = "linux")]
fn share_connection(details: Value) -> Kind {
    let asked: crate::tethering::ShareQuestion = serde_json::from_value(details).ok()?;
    let device = [("device", tilo_ui_base::i18n::ArgValue::Text(asked.device))];
    let mut facts = asking(
        crate::i18n::t_args("session-tether-ask-title", &device),
        Some(crate::i18n::t("session-tether-ask-body")),
    );
    facts.verb = crate::i18n::t("session-tether-ask-share");
    facts.decline = Some(crate::i18n::t("session-tether-ask-decline"));
    facts.by = desktop();
    Some((facts, Reply::Confirm))
}

/// "Let Ada's laptop use this device's camera for Calls?": another of the person's devices asks to
/// use this one's camera, microphone or scanner for the app it has in front, or to play the app in
/// front here with its game controller.
#[cfg(target_os = "linux")]
fn remote_use(details: Value) -> Kind {
    use tilo_ui_base::i18n::ArgValue;
    let asked: crate::remote_use::UseQuestion = serde_json::from_value(details).ok()?;
    let kind = crate::remote_use::kind_named(&asked.kind)?;
    let args = [
        ("device", ArgValue::Text(asked.device)),
        ("what", ArgValue::Text(crate::remote_use::what(kind))),
        ("app", ArgValue::Text(asked.app)),
    ];
    let controller = kind
        == tilo_workspace_service::workspaces::person_workspace::devices::RemoteKind::Controller;
    let (title, body) = if controller {
        (
            "session-remote-ask-controller-title",
            "session-remote-ask-controller-body",
        )
    } else {
        ("session-remote-ask-title", "session-remote-ask-body")
    };
    let mut facts = asking(
        crate::i18n::t_args(title, &args),
        Some(crate::i18n::t_args(body, &args)),
    );
    facts.verb = crate::i18n::t("session-remote-ask-allow");
    facts.decline = Some(crate::i18n::t("session-remote-ask-decline"));
    facts.by = desktop();
    Some((facts, Reply::Confirm))
}

/// "Continue Clair de lune here?": another of the person's devices handed this one what it played,
/// while nobody was at this device's screen to press the chip it offered.
#[cfg(target_os = "linux")]
fn continue_media(details: Value) -> Kind {
    let asked: crate::continuity::ContinueQuestion = serde_json::from_value(details).ok()?;
    let args = [
        ("media", tilo_ui_base::i18n::ArgValue::Text(asked.title)),
        ("app", tilo_ui_base::i18n::ArgValue::Text(asked.app)),
        ("device", tilo_ui_base::i18n::ArgValue::Text(asked.device)),
    ];
    let mut facts = asking(
        crate::i18n::t_args("session-media-ask-title", &args[..1]),
        Some(crate::i18n::t_args("session-media-ask-body", &args)),
    );
    facts.verb = crate::i18n::t("session-media-ask-continue");
    facts.decline = Some(crate::i18n::t("session-media-ask-decline"));
    facts.by = desktop();
    Some((facts, Reply::Confirm))
}

/// "Take the call from Ada's laptop?": another of the person's devices hands this one the call it
/// is in, which comes in here as it stood there on their yes.
#[cfg(target_os = "linux")]
fn take_call(details: Value) -> Kind {
    let asked: crate::call_move::TakeQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        crate::i18n::t_args(
            "call-move-ask-title",
            &[("device", tilo_ui_base::i18n::ArgValue::Text(asked.device))],
        ),
        Some(crate::i18n::t_args(
            "call-move-ask-body",
            &[("app", tilo_ui_base::i18n::ArgValue::Text(asked.call))],
        )),
    );
    facts.verb = crate::i18n::t("call-move-ask-take");
    facts.decline = Some(crate::i18n::t("call-move-ask-decline"));
    facts.by = desktop();
    Some((facts, Reply::Confirm))
}

/// "Take in “Plan” from Bo?": someone who may only read this workspace offers it a record, which
/// arrives as the person's own change, with its history and undo, on their yes.
#[cfg(target_os = "linux")]
fn take_offered(details: Value) -> Kind {
    use crate::i18n::{t, t_args};
    use tilo_ui_base::i18n::ArgValue::Text;
    let asked: crate::record_offers::TakeQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        t_args(
            "record-offer-ask-title",
            &[
                ("title", Text(asked.title)),
                ("who", Text(asked.who.clone())),
            ],
        ),
        Some(t_args(
            if asked.keep {
                "record-offer-ask-copy"
            } else {
                "record-offer-ask-move"
            },
            &[
                ("who", Text(asked.who)),
                ("from", Text(asked.from)),
                ("workspace", Text(asked.workspace)),
            ],
        )),
    );
    facts.verb = t("record-offer-ask-accept");
    facts.decline = Some(t("record-offer-ask-decline"));
    facts.by = desktop();
    Some((facts, Reply::Confirm))
}

/// The desktop itself, as the asker of its own questions: deleting a workspace, adding and
/// uninstalling apps are the shell's own doing, whoever asked for them.
#[cfg(target_os = "linux")]
fn desktop() -> AskedBy {
    AskedBy::App {
        app: crate::session_package::APP.to_owned(),
        title: crate::i18n::t("crash-notice-app-name"),
        author: None,
    }
}

/// "Add Krita to apps?": a program the person downloaded runs with no entry in their apps. The
/// program is shown as it will be listed (its artwork, its name, the file it runs from), and only
/// answers that cannot break anything are offered: adding it where it is, and for an `AppImage`,
/// one self-contained file by design, moving it into Applications too. Declining it is an answer
/// as well: that file is not asked about again.
#[cfg(target_os = "linux")]
fn add_app(details: Value) -> Kind {
    use crate::i18n::{t, t_args};
    let asked: crate::app_sheets::AddQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        t_args(
            "add-app-title",
            &[(
                "name",
                tilo_ui_base::i18n::ArgValue::Text(asked.name.clone()),
            )],
        ),
        Some(asked.file_name()),
    );
    facts.by = desktop();
    facts.picture = asked.artwork.as_deref().and_then(artwork);
    facts.decline = Some(t("add-app-decline"));
    if asked.appimage {
        facts
            .facts
            .push(fact(t("add-app-move"), t("add-app-move-detail")));
        // The choices stand in the order their answers are numbered: adding where it is first.
        facts.choices = vec![t("add-app-add"), t("add-app-move")];
        return Some((
            facts,
            Reply::Choose(vec![0, crate::app_sheets::MOVE_CHOICE]),
        ));
    }
    facts.verb = t("add-app-add");
    Some((facts, Reply::Confirm))
}

/// The largest artwork a question carries: a program's icon, never a document.
#[cfg(target_os = "linux")]
const MAX_ARTWORK_BYTES: u64 = 256 * 1024;

/// A program's artwork file as a picture its question carries, for the formats a picture is drawn
/// from; none for a file that is missing, too large to be an icon, or of another kind.
#[cfg(target_os = "linux")]
fn artwork(path: &str) -> Option<String> {
    use base64::Engine as _;
    let path = std::path::Path::new(path);
    let media = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return None,
    };
    if std::fs::metadata(path).ok()?.len() > MAX_ARTWORK_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(format!(
        "data:{media};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// "Uninstall Tilo Imager?": the one question asked before an app the person downloaded leaves
/// their apps, whichever surface it was asked from (Files, search, an agent). Every copy of it goes
/// to the Trash, each named with the folder it is in, so the person can restore any of them.
#[cfg(target_os = "linux")]
fn uninstall(details: Value) -> Kind {
    use crate::i18n::{t, t_args};
    let asked: crate::app_sheets::UninstallQuestion = serde_json::from_value(details).ok()?;
    let count = u32::try_from(asked.copies.len()).map_or(f64::MAX, f64::from);
    let mut facts = asking(
        t_args(
            "uninstall-title",
            &[(
                "name",
                tilo_ui_base::i18n::ArgValue::Text(asked.name.clone()),
            )],
        ),
        Some(t_args(
            "uninstall-files",
            &[("count", tilo_ui_base::i18n::ArgValue::Number(count))],
        )),
    );
    let home = asked.home.as_deref().map(std::path::Path::new);
    facts.facts.extend(asked.copies.iter().map(|copy| {
        let (file, folder) = copy_label(std::path::Path::new(copy), home);
        fact(folder, file)
    }));
    facts.by = desktop();
    facts.destructive = true;
    facts.verb = t("uninstall-action");
    facts.decline = Some(t("uninstall-cancel"));
    Some((facts, Reply::Confirm))
}

/// A copy's file name and the folder it is in, as the person knows it: `Downloads` under their
/// home, the full path elsewhere, and their home folder itself named as Home.
#[cfg(target_os = "linux")]
fn copy_label(copy: &std::path::Path, home: Option<&std::path::Path>) -> (String, String) {
    let name = copy.file_name().map_or_else(
        || copy.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let folder = copy.parent().map_or_else(String::new, |folder| {
        match home.and_then(|home| folder.strip_prefix(home).ok()) {
            Some(inside) if inside.as_os_str().is_empty() => {
                crate::i18n::t("uninstall-home-folder")
            }
            Some(inside) => inside.display().to_string(),
            None => folder.display().to_string(),
        }
    });
    (name, folder)
}

/// A program of this login asks to act as the person through Tilo's API, or as their agent in a
/// workspace.
#[cfg(target_os = "linux")]
fn program(who: &str, details: Value) -> Kind {
    let asked: crate::app_socket::ProgramAsked = serde_json::from_value(details).ok()?;
    let (title, detail) = match &asked.agent {
        None => (
            words("api-program-admission", &[("program", who)]),
            words("api-program-admission-detail", &[("path", &asked.program)]),
        ),
        Some(agent) => (
            words(
                "agent-admission",
                &[("workspace", &agent.workspace), ("agent", &agent.agent)],
            ),
            match agent.now {
                Some(_) => words("agent-admission-known", &[("agent", &agent.agent)]),
                None => t("agent-admission-detail"),
            },
        ),
    };
    let mut facts = asking(title, Some(detail));
    facts.by = AskedBy::Program {
        name: who.to_owned(),
        app_id: None,
    };
    // An agent the workspace already keeps answers for is told what it may do now; one new there
    // joins as the preset the person chooses.
    if let Some(agent) = asked.agent {
        if let Some(now) = agent.now {
            facts.facts.push(fact(t("agent-admission-now"), now));
        } else {
            // The shell wraps fact lines. A button has one line, so it carries only
            // the role name. Keep each choice at its index in the socket's preset list.
            let choices = (0..agent.presets.len()).collect();
            facts.choices = tilo_action_policy::agent_answers::Preset::ALL
                .into_iter()
                .take(agent.presets.len())
                .map(crate::agent_admission::preset_name)
                .collect();
            facts.facts.extend(agent.presets.into_iter().map(line));
            return Some((facts, Reply::Choose(choices)));
        }
    }
    let (choices, reply) = durations(false);
    facts.choices = choices;
    Some((facts, reply))
}

/// A file handed to a receiver that is not one of the person's devices: the person types the
/// fingerprint of the receiver's certificate, read off another channel than the one that carries
/// the file.
#[cfg(target_os = "linux")]
fn receiver(details: Value) -> Kind {
    use tilo_ui_base::i18n::ArgValue;
    let asked: tilo_app_host::nearby_send::VerifyQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        crate::i18n::t("airdrop-verify-title"),
        Some(crate::i18n::t_args(
            "airdrop-verify-detail",
            &[
                ("name", ArgValue::Text(wrapped(&asked.name))),
                ("bytes", ArgValue::Text(asked.bytes.to_string())),
                ("endpoint", ArgValue::Text(wrapped(&asked.endpoint))),
            ],
        )),
    );
    facts.takes = vec![take(crate::i18n::t("airdrop-verify-fingerprint"), false)];
    Some((facts, Reply::Fingerprint(asked.certificate)))
}

/// `value` broken into lines of at most [`REVIEW_WIDTH`] characters, so a file name or an
/// endpoint with no space to wrap at stays inside the question's card instead of running past
/// it. Every character is kept, in order: what the person reads is exactly what the receiver
/// would be sent and where to.
fn wrapped(value: &str) -> String {
    let mut lines = String::with_capacity(value.len());
    let mut column = 0_usize;
    for character in value.chars() {
        if column == REVIEW_WIDTH {
            lines.push('\n');
            column = 0;
        }
        lines.push(character);
        column = column.saturating_add(1);
    }
    lines
}

/// How wide a line of a security question's text stands, in characters.
const REVIEW_WIDTH: usize = 32;

fn account(who: &str, details: Value) -> Kind {
    let asked: AccountQuestion = serde_json::from_value(details).ok()?;
    let detail = asked
        .reason
        .unwrap_or_else(|| words("portal-account-detail", &[("app", who)]));
    Some((
        asking(words("portal-account-title", &[("app", who)]), Some(detail)),
        Reply::Confirm,
    ))
}

fn email(who: &str, details: Value) -> Kind {
    let asked: EmailQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        words("portal-email-title", &[("app", who)]),
        Some(t("portal-email-detail")),
    );
    let mut list = |key: &str, addresses: &[String]| {
        if !addresses.is_empty() {
            facts
                .facts
                .push(line(words(key, &[("addresses", &addresses.join(", "))])));
        }
    };
    list("portal-email-to", &asked.addresses);
    list("portal-email-cc", &asked.cc);
    list("portal-email-bcc", &asked.bcc);
    if let Some(subject) = &asked.subject {
        facts
            .facts
            .push(line(words("portal-email-subject", &[("subject", subject)])));
    }
    if !asked.attachments.is_empty() {
        facts.facts.push(line(words(
            "portal-email-attachments",
            &[("count", &asked.attachments.len().to_string())],
        )));
    }
    Some((facts, Reply::Confirm))
}

fn background(who: &str, details: Value) -> Kind {
    let asked: BackgroundQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        words("portal-background-title", &[("app", who)]),
        Some(asked.name),
    );
    facts.choices = vec![
        t("portal-background-background"),
        t("portal-background-running"),
        t("portal-background-active"),
    ];
    let rows = [BACKGROUND, RUNNING, ACTIVE].map(|result| result as usize);
    Some((facts, Reply::Choose(rows.to_vec())))
}

fn wallpaper(who: &str, details: Value) -> Kind {
    let asked: WallpaperQuestion = serde_json::from_value(details).ok()?;
    let where_ = t(match asked.set_on.as_str() {
        "lockscreen" => "portal-wallpaper-lockscreen",
        "both" => "portal-wallpaper-both",
        _ => "portal-wallpaper-background",
    });
    Some((
        asking(
            words("portal-wallpaper-title", &[("app", who)]),
            Some(words(
                "portal-wallpaper-detail",
                &[("app", who), ("where", &where_)],
            )),
        ),
        Reply::Confirm,
    ))
}

fn printing(who: &str, details: Value) -> Kind {
    let asked: PrintQuestion = serde_json::from_value(details).ok()?;
    let copies = tilo_ui_base::i18n::ArgValue::Number(f64::from(asked.copies));
    let mut facts = asking(
        words(
            "portal-print-title",
            &[("app", who), ("title", &asked.title)],
        ),
        Some(crate::i18n::t_args(
            "portal-print-detail",
            &[("copies", copies)],
        )),
    );
    // The printer the app suggests stands first.
    let first = asked.selected.min(asked.printers.len().saturating_sub(1));
    let mut order: Vec<usize> = (0..asked.printers.len()).collect();
    if first < order.len() {
        order.remove(first);
        order.insert(0, first);
    }
    facts.choices = order
        .iter()
        .filter_map(|at| asked.printers.get(*at).cloned())
        .collect();
    Some((facts, Reply::Choose(order)))
}

fn screenshot(who: &str, details: Value) -> Kind {
    let _asked: ScreenshotQuestion = serde_json::from_value(details).ok()?;
    Some((
        asking(
            words("portal-screenshot-title", &[("app", who)]),
            Some(t("portal-screenshot-detail")),
        ),
        Reply::Confirm,
    ))
}

fn usb(who: &str, details: Value) -> Kind {
    let asked: UsbQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        words("portal-usb-title", &[("app", who)]),
        Some(words("portal-usb-detail", &[("app", who)])),
    );
    facts.many = true;
    facts.choices = asked
        .devices
        .iter()
        .map(|device| {
            let label = device.label.clone().unwrap_or_else(|| device.id.clone());
            if device.writable {
                words("portal-usb-writable", &[("device", &label)])
            } else {
                label
            }
        })
        .collect();
    let names = asked.devices.into_iter().map(|device| device.id).collect();
    Some((facts, Reply::Rows(names)))
}

fn app_chooser(who: &str, details: Value) -> Kind {
    let asked: AppChooserQuestion = serde_json::from_value(details).ok()?;
    let what = asked
        .filename
        .clone()
        .or_else(|| asked.uri.clone())
        .unwrap_or_default();
    let mut facts = asking(
        t("portal-app-choice-title"),
        Some(if what.is_empty() {
            t("portal-app-choice-detail-any")
        } else {
            words("portal-app-choice-detail", &[("app", who), ("what", &what)])
        }),
    );
    // The app the person chose last time stands first.
    let last = asked
        .last_choice
        .as_ref()
        .and_then(|last| asked.choices.iter().position(|app| &app.id == last));
    let mut order: Vec<usize> = (0..asked.choices.len()).collect();
    if let Some(last) = last {
        order.remove(last);
        order.insert(0, last);
    }
    facts.choices = order
        .iter()
        .filter_map(|at| asked.choices.get(*at).map(|app| app.name.clone()))
        .collect();
    Some((facts, Reply::Choose(order)))
}

fn launcher(who: &str, details: Value) -> Kind {
    let asked: LauncherQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        words(
            "portal-launcher-title",
            &[("app", who), ("name", &asked.name)],
        ),
        Some(t("portal-launcher-detail")),
    );
    if asked.editable_name {
        facts.takes = vec![Take {
            initial: Some(asked.name.clone()),
            ..take(t("portal-launcher-name"), false)
        }];
    }
    if asked.editable_icon {
        facts.choices = vec![
            t("portal-launcher-app-icon"),
            t("portal-launcher-monogram-icon"),
            t("portal-launcher-web-icon"),
        ];
    }
    let icons = facts.choices.len();
    Some((
        facts,
        Reply::Launcher {
            name: asked.editable_name,
            icons,
        },
    ))
}

fn shortcuts(who: &str, details: Value) -> Kind {
    let asked: ShortcutsQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        words("portal-shortcuts-title", &[("app", who)]),
        Some(t("portal-shortcuts-detail")),
    );
    let mut bindings = Vec::new();
    for row in &asked.shortcuts {
        let name = row.description.clone().unwrap_or_else(|| row.id.clone());
        match (row.status.as_deref(), &row.taken_by) {
            (Some("reserved"), _) => facts
                .facts
                .push(fact(name.clone(), t("portal-shortcut-reserved"))),
            (Some("taken"), Some(app)) => facts.facts.push(fact(
                name.clone(),
                words("portal-shortcut-taken", &[("app", &claimant(app))]),
            )),
            _ => {}
        }
        facts.takes.push(Take {
            initial: row
                .trigger
                .as_deref()
                .and_then(Trigger::parse)
                .map(|_| row.trigger.clone().unwrap_or_default()),
            chord: true,
            ..take(name, false)
        });
        bindings.push(Binding {
            id: row.id.clone(),
            proposed: row.trigger.clone(),
        });
    }
    Some((facts, Reply::Bind(bindings)))
}

fn share(who: &str, details: Value, remote: bool) -> Kind {
    let asked: ShareQuestion = serde_json::from_value(details).ok()?;
    let mut facts = asking(
        words(
            if remote {
                "portal-remote-title"
            } else {
                "portal-share-title"
            },
            &[("app", who)],
        ),
        Some(words(
            if remote {
                "portal-remote-detail"
            } else {
                "portal-share-detail"
            },
            &[("app", who)],
        )),
    );
    if !asked.devices.is_empty() {
        facts.facts.push(line(words(
            "portal-remote-devices",
            &[("devices", &asked.devices.join(", "))],
        )));
    }
    facts.choices = asked.sources.iter().map(source_label).collect();
    let names = asked
        .sources
        .into_iter()
        .map(|source| source.choice)
        .collect();
    // Several sources are picked together only where the app asked for several.
    facts.many = asked.multiple;
    Some((
        facts,
        if asked.multiple {
            Reply::Rows(names)
        } else {
            Reply::Pick(names)
        },
    ))
}

/// How the source the app offers reads.
fn source_label(source: &OfferedSource) -> String {
    match (&source.app_id, source.kind) {
        (Some(app), SourceKind::Window) => format!("{}: {}", claimant(app), source.label),
        _ => source.label.clone(),
    }
}

/// The file chooser: the files or the place, picked on the device that asked.
fn files(who: &str, details: Value, workspace: Option<&str>) -> Kind {
    let asked: FileChooserQuestion = serde_json::from_value(details).ok()?;
    let title = if asked.title.is_empty() {
        words("portal-files-title", &[("app", who)])
    } else {
        asked.title.clone()
    };
    let mut facts = asking(title, None);
    if asked.writable_directory {
        facts
            .facts
            .push(line(words("portal-files-writable-folder", &[("app", who)])));
    }
    facts.files = Some(FilesAsked {
        mode: if asked.directory {
            FilesMode::Folder
        } else if asked.save {
            FilesMode::Save
        } else {
            FilesMode::Open
        },
        many: asked.multiple,
        types: asked
            .filters
            .iter()
            .map(|filter| FileType {
                label: filter.label.clone(),
                patterns: filter
                    .extensions
                    .iter()
                    .map(|extension| format!("*.{extension}"))
                    .collect(),
            })
            .collect(),
        name: asked.current_name.clone(),
        folder: files_folder_for(workspace, asked.save),
    });
    Some((facts, Reply::Files))
}

/// The folder a files question opens in: for a place to save a file, the workspace's own folder
/// in the mount this device serves its files at (a file written there is the workspace's, which
/// is the one the app asks it for), and the person's home for a file or a folder they pick. A
/// folder picked is read by the app that asked, and the workspace's mount is the session's to
/// serve: an app reading it by itself finds nothing.
fn files_folder_for(workspace: Option<&str>, save: bool) -> Option<String> {
    if !save {
        return tilo_paths::home().map(|home| home.display().to_string());
    }
    files_folder(workspace)
}

/// The workspace's own folder in the mount this device serves its files at, and the person's
/// home where it serves none, for a place to save a file.
fn files_folder(workspace: Option<&str>) -> Option<String> {
    workspace
        .and_then(|workspace| {
            tilo_app_launch::downloaded::workspace_roots()
                .into_iter()
                .find_map(|root| {
                    tilo_paths::workspace_tree(&root, workspace).filter(|folder| folder.is_dir())
                })
        })
        .map(|folder| folder.display().to_string())
        .or_else(|| tilo_paths::home().map(|home| home.display().to_string()))
}

/// The administrator's password, which reaches polkit's helper and nothing else.
fn authentication(details: Value) -> Kind {
    let asked: AuthenticateDetails = serde_json::from_value(details).ok()?;
    let mut facts = asking(asked.message.clone(), Some(t("portal-auth-heading")));
    facts.verb = t("portal-auth-approve");
    facts.decline = Some(t("portal-auth-cancel"));
    facts
        .facts
        .push(fact(t("portal-auth-action"), asked.action_id.clone()));
    facts.by = AskedBy::Program {
        name: t("portal-auth-heading"),
        app_id: None,
    };
    facts.retry = asked.notice.as_ref().map(|notice| match notice {
        Notice::Message { key } => t(key),
        Notice::Verbatim(text) => text.clone(),
    });
    // PAM separates the prompt from inline input. Here it labels a separate field.
    let prompt = asked.prompt.trim_end().trim_end_matches(':').trim_end();
    facts.takes = vec![Take {
        shown: asked.echo,
        ..take(prompt.to_owned(), true)
    }];
    // More than one identity may authorise it: picking one is the choice, the one asked for first.
    let mut order: Vec<usize> = (0..asked.identities.len()).collect();
    if asked.identity < order.len() {
        order.remove(asked.identity);
        order.insert(0, asked.identity);
    }
    if asked.identities.len() > 1 {
        facts.choices = order
            .iter()
            .filter_map(|at| asked.identities.get(*at).cloned())
            .collect();
    }
    Some((facts, Reply::Password { order }))
}

/// What a service says, in the person's words.
fn say(text: &Words) -> String {
    match text {
        Words::Message { key, args } => {
            let resolved: Vec<(String, String)> = args
                .iter()
                .map(|(name, value)| (name.clone(), say(value)))
                .collect();
            let borrowed: Vec<(&str, &str)> = resolved
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            words(key, &borrowed)
        }
        Words::Verbatim(text) => text.clone(),
    }
}

/// A network's secrets: the fields it asks for, typed into the card and handed to the network
/// agent alone.
fn network_secrets(details: Value) -> Kind {
    let asked: SecretsDetails = serde_json::from_value(details).ok()?;
    let retry_line = t("portal-network-retry");
    let mut retried = false;
    let detail: Vec<String> = asked
        .detail
        .iter()
        .map(say)
        .filter(|line| {
            retried |= *line == retry_line;
            *line != retry_line
        })
        .collect();
    let mut facts = asking(say(&asked.title), None);
    facts.facts = detail.into_iter().map(line).collect();
    if let Some(network) = &asked.network {
        facts.on = Some(network.clone());
    }
    facts.by = AskedBy::Program {
        name: t("portal-network-asker"),
        app_id: None,
    };
    let refused = asked.refusal.as_ref().map(|refusal| t(&refusal.key));
    let Some(sim) = &asked.sim else {
        facts.takes = asked
            .fields
            .iter()
            .map(|field| Take {
                label: say(&field.label),
                // Everything a network asks for is its secret: the user name of a sign-in
                // included, which is kept by `NetworkManager`, never by the record.
                secret: true,
                shown: !field.masked,
                initial: None,
                chord: false,
            })
            .collect();
        facts.retry = refused.or_else(|| retried.then_some(retry_line));
        if let Some(rule) = asked
            .fields
            .iter()
            .find(|field| field.rule == FieldRule::WpaPassphrase)
            .map(|_| t("portal-secret-wifi-length"))
        {
            facts.facts.push(line(rule));
        }
        let remember = asked.remember.is_some();
        if remember {
            facts.choices = vec![t("portal-connect"), t("portal-remember-device")];
        }
        return Some((facts, Reply::Secrets { remember }));
    };
    if let Some(left) = sim.attempts_left {
        facts.facts.push(line(words(
            "portal-sim-attempts-left",
            &[("count", &left.to_string())],
        )));
    }
    match sim.step {
        SimUnlockStep::Pin => {
            facts.takes = vec![take(
                asked
                    .fields
                    .first()
                    .map_or_else(|| t("portal-network-sim-pin"), |field| say(&field.label)),
                true,
            )];
            facts.retry = refused.or_else(|| retried.then(|| t("portal-sim-pin-wrong")));
            Some((facts, Reply::Secrets { remember: false }))
        }
        // The new PIN is asked twice so a typo does not lock the SIM again.
        SimUnlockStep::Puk => {
            facts.takes = vec![
                take(t("portal-sim-puk"), true),
                take(t("portal-sim-new-pin"), true),
                take(t("portal-sim-new-pin-again"), true),
            ];
            facts.retry = refused;
            Some((facts, Reply::Puk))
        }
    }
}

/// A network the person may join, which asks for its password next.
fn cannot_join(details: Value) -> Kind {
    let asked: CannotJoinDetails = serde_json::from_value(details).ok()?;
    let mut facts = asking(say(&asked.title), Some(say(&asked.body)));
    facts.choices = vec![say(&asked.join)];
    facts.by = AskedBy::Program {
        name: t("portal-network-asker"),
        app_id: None,
    };
    Some((facts, Reply::Choose(vec![0])))
}

/// A device pairing, as the device's method asks it.
fn pairing(details: Value) -> Kind {
    let asked: PairingDetails = serde_json::from_value(details).ok()?;
    let device = asked.device.clone();
    let explain = |key: &str| words(key, &[("device", &device)]);
    let title = |key: &str| words(key, &[("device", &device)]);
    let code = |facts: &mut AskedFacts| {
        if let Some(code) = &asked.code {
            facts
                .facts
                .push(fact(t("bluetooth-prompt-code"), code.clone()));
        }
    };
    let (mut facts, reply) = match asked.method {
        PairingMethod::ConfirmPasskey => {
            let mut facts = asking(
                title("bluetooth-prompt-title-confirm-passkey"),
                Some(explain("bluetooth-prompt-explain-confirm-passkey")),
            );
            code(&mut facts);
            (facts, Reply::Agree)
        }
        PairingMethod::ConfirmPairing => (
            asking(
                title("bluetooth-prompt-title-confirm-pairing"),
                Some(explain("bluetooth-prompt-explain-confirm-pairing")),
            ),
            Reply::Agree,
        ),
        PairingMethod::AuthorizeService => {
            let mut facts = asking(
                title("bluetooth-prompt-title-authorize-service"),
                Some(explain("bluetooth-prompt-explain-authorize-service")),
            );
            if let Some(service) = asked
                .service_key
                .as_deref()
                .map(t)
                .or_else(|| asked.service.clone())
            {
                facts.facts.push(line(words(
                    "bluetooth-prompt-service",
                    &[("service", &service)],
                )));
            }
            (facts, Reply::Agree)
        }
        PairingMethod::EnterPasskey | PairingMethod::EnterPin => {
            let (key, secret) = if asked.method == PairingMethod::EnterPasskey {
                ("bluetooth-prompt-title-request-passkey", false)
            } else {
                ("bluetooth-prompt-title-request-pin", true)
            };
            let mut facts = asking(
                title(key),
                Some(explain("bluetooth-prompt-explain-request")),
            );
            facts.takes = vec![take(t("bluetooth-prompt-code"), secret)];
            (facts, Reply::Entry)
        }
        // A code on show asks nothing: it is a notice ([`code_on_show`]).
        PairingMethod::DisplayPasskey | PairingMethod::DisplayPin => return None,
    };
    facts.by = AskedBy::Device(tilo_actions::remote::asked::Named {
        id: asked.device_path,
        name: device.clone(),
    });
    Some((facts, reply))
}

/// A pairing that shows a code to type on the other device: the notice saying it, which the
/// person stops the pairing from. `None` for every other pairing.
fn code_on_show(details: Value) -> Option<Shown> {
    let asked: PairingDetails = serde_json::from_value(details).ok()?;
    if !matches!(
        asked.method,
        PairingMethod::DisplayPasskey | PairingMethod::DisplayPin
    ) {
        return None;
    }
    let device = asked.device.as_str();
    let mut body = vec![words(
        "bluetooth-prompt-explain-display",
        &[("device", device)],
    )];
    if let Some(code) = &asked.code {
        body.push(code.clone());
    }
    if let Some(entered) = asked.entered {
        body.push(words(
            "bluetooth-prompt-digits-entered",
            &[("entered", &entered.to_string())],
        ));
    }
    Some(Shown {
        from: device.to_owned(),
        title: words("bluetooth-prompt-title-display", &[("device", device)]),
        body: body.join("\n"),
        stop: t("bluetooth-prompt-cancel"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file or folder question opens in the person's home, which the app that asked can read;
    /// only a place to save opens in the workspace's own mount, whose files the session serves.
    #[test]
    fn only_a_save_question_opens_in_the_workspaces_folder() {
        let home = tilo_paths::home().map(|home| home.display().to_string());
        assert_eq!(files_folder_for(Some("a-workspace"), false), home);
        assert_eq!(files_folder_for(None, false), home);
        assert_eq!(files_folder_for(None, true), home);
    }

    #[test]
    fn a_declared_domain_is_shown_as_the_reach_it_is() {
        let (facts, reply) = reach(
            "Discord",
            serde_json::json!({
                "hosts": ["*.discord.media", "discord.com"],
                "calls": true,
            }),
        )
        .expect("the question is shown");
        assert!(matches!(reply, Reply::Confirm));
        assert_eq!(
            facts.facts,
            vec![
                line(words("portal-network-hosts", &[("app", "Discord")])),
                fact(
                    t("portal-network-site"),
                    words("portal-network-site-domain", &[("domain", "discord.media")]),
                ),
                fact(t("portal-network-site"), "discord.com".to_owned()),
                line(t("portal-network-calls")),
            ]
        );

        // `*` is said as any site and lists none.
        let (any, _) =
            reach("Mail", serde_json::json!({"hosts": ["*"]})).expect("the question is shown");
        assert_eq!(
            any.facts,
            vec![line(words("portal-network-any", &[("app", "Mail")]))]
        );
        assert_eq!(
            any.words,
            words(
                "portal-access-title",
                &[("app", "Mail"), ("what", &t("portal-access-network"))]
            )
        );
    }

    /// "Delete Design studio?": the question names the workspace and what goes with it, its yes is
    /// the destructive answer that says it deletes, and declining it (the answer under the
    /// keyboard) is the one that keeps it.
    #[cfg(target_os = "linux")]
    #[test]
    fn deleting_a_workspace_names_it_and_its_yes_is_the_destructive_one() {
        crate::i18n::ensure();
        let (facts, reply) = delete_workspace(serde_json::json!({"name": "Design studio"}))
            .expect("the question is shown");
        assert!(matches!(reply, Reply::Confirm));
        assert_eq!(facts.words, "Delete Design studio?");
        assert_eq!(facts.facts.len(), 1);
        assert!(
            facts.facts[0]
                .value
                .starts_with("Everything in this workspace goes with it")
        );
        assert!(facts.destructive, "Undo cannot bring a workspace back");
        assert_eq!(facts.verb, "Delete", "the yes says what it does");
        assert_eq!(
            facts.decline.as_deref(),
            Some("Keep"),
            "and the way out keeps it"
        );
        assert!(facts.plural.is_none(), "and is never answered for good");
    }

    /// "Add Krita to apps?": an `AppImage` is shown as it will be listed and is offered the move;
    /// a program from a tarball is offered none; declining is worded as not adding it.
    #[cfg(target_os = "linux")]
    #[test]
    fn adding_a_program_shows_it_and_offers_the_move_only_for_an_appimage() {
        let home = tempfile::tempdir().expect("a folder");
        let icon = home.path().join("krita.png");
        std::fs::write(&icon, b"\x89PNG").expect("an icon");
        let (facts, reply) = add_app(serde_json::json!({
            "name": "Krita",
            "file": "/home/ute/Downloads/krita-5.2.AppImage",
            "appimage": true,
            "artwork": icon,
        }))
        .expect("the question is shown");
        assert_eq!(facts.words, "Add Krita to apps?");
        assert_eq!(
            facts.facts[0].value, "krita-5.2.AppImage",
            "the file it runs from"
        );
        assert_eq!(facts.choices, ["Add to apps", "Move to Applications"]);
        assert!(
            matches!(reply, Reply::Choose(ref choices) if *choices == [0, crate::app_sheets::MOVE_CHOICE])
        );
        assert_eq!(facts.decline.as_deref(), Some("Don't add"));
        assert!(
            facts
                .picture
                .as_deref()
                .is_some_and(|picture| picture.starts_with("data:image/png;base64,")),
            "the program's own artwork stands beside the question"
        );
        assert!(!facts.destructive, "adding takes nothing away");

        let (loose, reply) = add_app(serde_json::json!({
            "name": "Krita",
            "file": "/home/ute/Downloads/krita-5.2/bin/krita",
            "appimage": false,
        }))
        .expect("the question is shown");
        assert!(loose.choices.is_empty(), "a loose program is never moved");
        assert_eq!(loose.verb, "Add to apps");
        assert!(loose.picture.is_none());
        assert!(matches!(reply, Reply::Confirm));
    }

    /// "Uninstall Tilo Imager?": every copy that goes to the Trash, each named with the folder it is
    /// in as the person knows it, and Cancel as the way out.
    #[cfg(target_os = "linux")]
    #[test]
    fn uninstalling_names_every_copy_and_the_folder_it_is_in() {
        let (facts, reply) = uninstall(serde_json::json!({
            "desktop_id": "tilo-downloaded-tilo-imager",
            "name": "Tilo Imager",
            "copies": [
                "/home/ute/Applications/tilo-imager.AppImage",
                "/home/ute/tilo-imager.AppImage",
                "/opt/tools/tilo-imager.AppImage",
            ],
            "home": "/home/ute",
        }))
        .expect("the question is shown");
        assert!(matches!(reply, Reply::Confirm));
        assert_eq!(facts.words, "Uninstall Tilo Imager?");
        assert_eq!(
            facts.facts[0].value,
            "All 3 copies go to the Trash, where you can restore them."
        );
        assert_eq!(
            facts.facts[1..],
            [
                fact("Applications".to_owned(), "tilo-imager.AppImage".to_owned()),
                fact("Home".to_owned(), "tilo-imager.AppImage".to_owned()),
                fact("/opt/tools".to_owned(), "tilo-imager.AppImage".to_owned()),
            ]
        );
        assert_eq!(facts.verb, "Uninstall");
        assert_eq!(facts.decline.as_deref(), Some("Cancel"));
        assert!(facts.destructive);

        let (one, _) = uninstall(serde_json::json!({
            "desktop_id": "tilo-downloaded-tilo-imager",
            "name": "Tilo Imager",
            "copies": ["/home/ute/Downloads/tilo-imager"],
            "home": "/home/ute",
        }))
        .expect("the question is shown");
        assert_eq!(
            one.facts[0].value,
            "Its file goes to the Trash, where you can restore it."
        );
        assert_eq!(
            one.facts[1],
            fact("Downloads".to_owned(), "tilo-imager".to_owned())
        );
    }
}
