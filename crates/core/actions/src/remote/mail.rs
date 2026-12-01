//! Mail accounts, reading, search, and sending contract (`so.tilo.mail` / `mail.accounts`).

use serde::{Deserialize, Serialize};

remote_target!(tilo_app_id::apps::MAIL, "mail.accounts");

pub const LIST: &str = "list";
pub const WATCH: &str = "watch";
pub const ADD_MAIL: &str = "add-mail";
pub const REMOVE: &str = "remove";
pub const FETCH: &str = "fetch";
pub const BEGIN_SEND: &str = "begin-send";
pub const SEND_PIECE: &str = "send-piece";
pub const SEND: &str = "send";
pub const MARK: &str = "mark";
pub const READ: &str = "read";
pub const SEARCH: &str = "search";
pub const SAVE_DRAFT: &str = "save-draft";
pub const ARRIVED: &str = "arrived";
pub const ASSISTANT: &str = "assistant";
pub const ASSISTANTS: &str = "assistants";
pub const CONNECT: &str = "connect";
pub const DISCOVER: &str = "discover";

pub const MAX_FOUND: u32 = 25;
pub const MAX_SEND_FILES: usize = 16;
pub const MAX_SEND_FILE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_SEND_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_SEND_PIECE_BYTES: usize = 256 * 1024;

const fn default_imaps_port() -> u16 {
    993
}
const fn default_submissions_port() -> u16 {
    465
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddMailAccount {
    pub address: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub incoming_host: String,
    #[serde(default = "default_imaps_port")]
    pub incoming_port: u16,
    pub outgoing_host: String,
    #[serde(default = "default_submissions_port")]
    pub outgoing_port: u16,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub identities: Vec<String>,
}

impl std::fmt::Debug for AddMailAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddMailAccount")
            .field("address", &self.address)
            .field("display_name", &self.display_name)
            .field("username", &self.username)
            .field("incoming_host", &self.incoming_host)
            .field("incoming_port", &self.incoming_port)
            .field("outgoing_host", &self.outgoing_host)
            .field("outgoing_port", &self.outgoing_port)
            .finish_non_exhaustive()
    }
}

wire_structs! {
    camel_strict MailAccount { id: String, address: String, display_name: String, incoming_host: String, incoming_port: u16, outgoing_host: String, outgoing_port: u16, has_secret: bool }
    camel_strict MailAccounts { accounts: Vec<MailAccount>, @def active: String }
    camel_strict_raw AddMailWithItem {
        address: String, @def display_name: String, @opt username: Option<String>, incoming_host: String,
        #[serde(default = "default_imaps_port")] incoming_port: u16, outgoing_host: String,
        #[serde(default = "default_submissions_port")] outgoing_port: u16,
        password: String, @str reason: String,
    }
    camel_strict_raw DiscoverMail { address: String }
    camel_strict DiscoveredMailServers { address: String, incoming_host: String, incoming_port: u16, outgoing_host: String, outgoing_port: u16, @opt username: Option<String>, @def found: String, @opt own_sign_in: Option<String> }
    camel_strict MailAddress { @opt name: Option<String>, email: String }
    camel_strict MailAttachment { filename: String, mime: String, size: u64, @opt inline_id: Option<String> }
    camel_strict FetchedMessage {
        uid: u32, @opt message_id: Option<String>, @opt in_reply_to: Option<String>, from: MailAddress,
        @def to: Vec<MailAddress>, @def cc: Vec<MailAddress>, subject: String, body: String, @opt html_body: Option<String>,
        @def attachments: Vec<MailAttachment>, minutes: i64, read: bool, starred: bool, @flag partial: bool,
    }
    camel_strict MailFlag { uid: u32, read: bool, starred: bool }
    camel_strict FetchMail { account: String, folder: String, @opt known_uid: Option<u32>, @opt known_uid_validity: Option<u32>, @opt before_uid: Option<u32>, @opt limit: Option<u32> }
    camel_strict FetchedMail { account: String, folder: String, uid_validity: u32, reset: bool, has_older: bool, newest_uid: u32, messages: Vec<FetchedMessage>, @def flags: Vec<MailFlag> }
    camel_strict ReadMail { account: String, folder: String, uid: u32, uid_validity: u32 }
    camel_strict SearchMail { account: String, @vec folders: Vec<String>, @opt text: Option<String>, @opt from: Option<String>, @opt to: Option<String>, @opt subject: Option<String>, @opt limit: Option<u32> }
    camel_strict FoundMail { folders: Vec<FoundFolder> }
    camel_strict FoundFolder { folder: String, uid_validity: u32, messages: Vec<FetchedMessage> }
    camel_strict MailArrival {
        seq: u64, id: String, at_ms: i64, account: String, folder: String, uid: u32, uid_validity: u32,
        @opt message_id: Option<String>, @opt in_reply_to: Option<String>, from: MailAddress,
        @def to: Vec<MailAddress>, @def cc: Vec<MailAddress>, subject: String, excerpt: String,
        @def attachments: Vec<MailAttachment>, minutes: i64,
    }
    camel_strict AssistantAccess { account: String, agent: String, may: bool }
    camel_strict AccountAssistants { account: String, agents: Vec<String> }
    camel_strict ArrivedAfter { @def after: u64 }
    camel_strict MailArrivals { arrivals: Vec<MailArrival>, newest: u64 }
    camel_strict SendMail {
        account: String, @opt from_name: Option<String>, from_address: String, to: String, @def cc: String,
        @def bcc: String, subject: String, body: String, @opt html_body: Option<String>,
        @opt message_id: Option<String>, @opt in_reply_to: Option<String>, @def references: Vec<String>,
    }
    camel_strict BeginSend { message: SendMail, @opt calendar_ics: Option<String>, @def files: Vec<SendFile> }
    camel_strict SendFile { filename: String, mime: String, size: u64 }
    camel_strict_raw StartedSend { send: String }
    camel_strict SendPiece { send: String, file: u32, offset: u64, bytes: String }
    camel_strict PieceKept { written: u64 }
    camel_strict SendId { send: String }
    camel_strict SentMail { @opt unfiled: Option<String> }
    camel_strict MarkMail { account: String, folder: String, uid: u32, uid_validity: u32, @opt read: Option<bool>, @opt starred: Option<bool>, @opt to_folder: Option<String>, @def delete: bool }
}

impl MailArrival {
    #[must_use]
    pub fn facts(&self) -> serde_json::Map<String, serde_json::Value> {
        let addrs = |list: &[MailAddress]| {
            list.iter()
                .map(|a| a.email.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        match serde_json::json!({
            "id": self.id, "account": self.account, "folder": self.folder, "uid": self.uid, "uidValidity": self.uid_validity,
            "from": self.from.email, "fromName": self.from.name.as_deref().unwrap_or_default(),
            "to": addrs(&self.to), "cc": addrs(&self.cc), "subject": self.subject, "excerpt": self.excerpt,
            "messageId": self.message_id.as_deref().unwrap_or_default(), "inReplyTo": self.in_reply_to.as_deref().unwrap_or_default(),
            "hasAttachments": !self.attachments.is_empty(), "attachments": self.attachments.iter().map(|a| a.filename.as_str()).collect::<Vec<_>>(),
            "atMs": self.at_ms, "minutes": self.minutes,
        }) {
            serde_json::Value::Object(map) => map,
            _ => serde_json::Map::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;
    use crate::api::ActionAddress;
    use serde_json::json;

    #[test]
    fn mail_contract_hides_secrets_defaults_ports_and_round_trips() {
        assert_eq!(
            target(CONNECT).address,
            ActionAddress::new("mail.accounts", "connect")
        );
        let adding: AddMailAccount = serde_json::from_value(json!({"address": "ada@example.com", "incomingHost": "imap.example.com", "outgoingHost": "smtp.example.com", "password": "hunter2"})).unwrap();
        assert!(
            adding.incoming_port == 993
                && adding.outgoing_port == 465
                && !format!("{adding:?}").contains("hunter2")
        );
        assert!(
            serde_json::to_value(
                serde_json::from_value::<FetchMail>(json!({"account": "a", "folder": "inbox"}))
                    .unwrap()
            )
            .unwrap()
            .get("limit")
            .is_none()
        );
        let send: SendMail = serde_json::from_value(json!({"account": "a", "fromAddress": "a", "to": "b", "bcc": "c", "subject": "s", "body": "x"})).unwrap();
        assert_eq!((send.cc.as_str(), send.bcc.as_str()), ("", "c"));
        let begin: BeginSend = serde_json::from_value(json!({"message": {"account": "a", "fromAddress": "a", "to": "b", "subject": "s", "body": "x"}, "files": [{"filename": "c.pdf", "mime": "application/pdf", "size": 1024}]})).unwrap();
        assert!(
            begin.files[0].filename == "c.pdf"
                && serde_json::to_value(PieceKept { written: 514 }).unwrap()["written"] == 514
        );
    }
}
