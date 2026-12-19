#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::arithmetic_side_effects,
    dead_code,
    unused_imports,
    reason = "pixels of a small frame: coordinates and counts are tiny, and the arithmetic is the comparison itself"
)]

use std::rc::Rc;
use std::sync::Arc;

use collaboration::{CollabRequest, CollaborationManager, RouteSpec};
use tilo_render_protocol::channel::Channel;
use tilo_render_protocol::patch::unix::ChannelTransport;
use tilolang_process::TilolangProcess;
use tilolang_process::hosted::{Hosted, Spec};
use tilolang_process::phrases::Phrases;
use tilolang_process::testing::{Broker, Inbox, Sent};
use tilolang_process::window::hosted::HostedWindow;
use tilolang_tilo::runtime::store::Store as _;
use ui::headless::Driver;
use ui::widget::Widget;

use crate::settle::{self, Woken};

#[allow(
    dead_code,
    reason = "shared hosted package helpers across split binaries"
)]
#[path = "hosted/packages.rs"]
mod packages;
#[allow(unused_imports, reason = "re-exported for hosted submodules")]
use packages::{package, package_of};

include!("hosted/support.rs");

#[path = "hosted/inline_tests.rs"]
mod inline_tests;

#[path = "hosted/answer_elsewhere.rs"]
mod answer_elsewhere;
#[path = "hosted/api.rs"]
mod api;
#[path = "hosted/calendar.rs"]
mod calendar;
#[path = "hosted/capture.rs"]
mod capture;
#[path = "hosted/chat.rs"]
mod chat;
#[path = "hosted/clipboard.rs"]
mod clipboard;
#[path = "hosted/contacts_rows.rs"]
mod contacts_rows;
#[path = "hosted/cost.rs"]
mod cost;
#[path = "hosted/counter.rs"]
mod counter;
#[path = "hosted/drawn_targets.rs"]
mod drawn_targets;
#[path = "hosted/emoji.rs"]
mod emoji;
#[path = "hosted/facts.rs"]
mod facts;
#[path = "hosted/files_pdf.rs"]
mod files_pdf;
#[path = "hosted/history_undo.rs"]
mod history_undo;
#[path = "hosted/language.rs"]
mod language;
#[path = "hosted/later_builds.rs"]
mod later_builds;
#[path = "hosted/local_asks.rs"]
mod local_asks;
#[path = "hosted/members.rs"]
mod members;
#[path = "hosted/narrow.rs"]
mod narrow;
#[path = "hosted/on_page.rs"]
mod on_page;
#[path = "hosted/photos_import.rs"]
mod photos_import;
#[path = "hosted/refusal_shots.rs"]
mod refusal_shots;
#[path = "hosted/row_press.rs"]
mod row_press;
#[path = "hosted/secret_focus.rs"]
mod secret_focus;
#[path = "hosted/selection.rs"]
mod selection;
#[path = "hosted/shortcuts.rs"]
mod shortcuts;
#[path = "hosted/slides_present.rs"]
mod slides_present;
#[path = "hosted/slides_words.rs"]
mod slides_words;
#[cfg(target_os = "linux")]
#[path = "hosted/terminal_shell.rs"]
mod terminal_shell;
#[path = "hosted/ticking.rs"]
mod ticking;
#[path = "hosted/two_windows.rs"]
mod two_windows;
#[path = "hosted/typing.rs"]
mod typing;
#[path = "hosted/typst.rs"]
mod typst;
