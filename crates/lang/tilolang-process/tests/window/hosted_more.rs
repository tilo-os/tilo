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

#[path = "hosted/app_prefs.rs"]
mod app_prefs;
#[path = "hosted/assistant.rs"]
mod assistant;
#[path = "hosted/availability.rs"]
mod availability;
#[path = "hosted/blank.rs"]
mod blank;
#[path = "hosted/books.rs"]
mod books;
#[path = "hosted/calculator.rs"]
mod calculator;
#[path = "hosted/code_editor.rs"]
mod code_editor;
#[path = "hosted/controls.rs"]
mod controls;
#[path = "hosted/delivered_call.rs"]
mod delivered_call;
#[path = "hosted/find.rs"]
mod find;
#[path = "hosted/form_answers.rs"]
mod form_answers;
#[path = "hosted/history.rs"]
mod history;
#[path = "hosted/job_press.rs"]
mod job_press;
#[path = "hosted/mail.rs"]
mod mail;
#[path = "hosted/marks.rs"]
mod marks;
#[path = "hosted/menus.rs"]
mod menus;
#[path = "hosted/notes_edit.rs"]
mod notes_edit;
#[path = "hosted/offers.rs"]
mod offers;
#[path = "hosted/passwords.rs"]
mod passwords;
#[path = "hosted/personal.rs"]
mod personal;
#[path = "hosted/place_switch.rs"]
mod place_switch;
#[path = "hosted/places.rs"]
mod places;
#[path = "hosted/presence.rs"]
mod presence;
#[path = "hosted/reaching.rs"]
mod reaching;
#[path = "hosted/readings.rs"]
mod readings;
#[path = "hosted/remote_form.rs"]
mod remote_form;
#[path = "hosted/tasks_board.rs"]
mod tasks_board;
#[path = "hosted/undo.rs"]
mod undo;
#[path = "hosted/window.rs"]
mod window;
#[path = "hosted/workspaces.rs"]
mod workspaces;
#[path = "hosted/writing.rs"]
mod writing;
