//! Self-service iMessage / SMS pairing contract (`so.tilo.assistant` / `assistant.imessage`).

remote_target!(tilo_app_id::apps::ASSISTANT, "assistant.imessage");

pub const STATUS: &str = "status";
pub const BEGIN_LINK: &str = "begin-pairing";
pub const CANCEL_LINK: &str = "cancel-pairing";
pub const INSPECT_CLAIM: &str = "inspect-claim";
pub const CONFIRM_CLAIM: &str = "confirm-claim";
pub const DISCONNECT: &str = "disconnect";
pub const MAX_CLAIM_TOKEN_BYTES: usize = 128;

wire_structs! {
    camel PendingLink {
        code: String, expires_at_ms: i64, sms_url: String, message_body: String,
    }
    camel IMessageStatus {
        available: bool,
        @opt assistant_number: Option<String>,
        @opt connected_phone: Option<String>,
        @opt workspace: Option<String>,
        @def opted_out: bool,
        @opt pending: Option<PendingLink>,
    }
    camel ClaimPreview { token: String, phone_number: String, expires_at_ms: i64 }
    camel_strict BeginLink { @opt workspace: Option<String> }
    camel_strict ClaimToken { token: String, @opt workspace: Option<String> }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;
    use crate::api::ActionAddress;

    #[test]
    fn targets_and_wire_shapes_follow_assistant_contract() {
        assert_eq!(
            target(STATUS).address,
            ActionAddress::new("assistant.imessage", "status")
        );
        let sample = IMessageStatus {
            available: true,
            assistant_number: Some("+16282900092".into()),
            pending: Some(PendingLink {
                code: "K7M9-P4X2".into(),
                expires_at_ms: 1_700_000_600_000,
                sms_url: "sms:+16282900092?&body=Connect%20Tilo%20K7M9-P4X2".into(),
                message_body: "Connect Tilo K7M9-P4X2".into(),
            }),
            ..IMessageStatus::default()
        };
        let encoded = serde_json::to_value(&sample).unwrap();
        assert_eq!(encoded["assistantNumber"], "+16282900092");
        assert!(encoded.get("connectedPhone").is_none());
        assert_eq!(
            serde_json::from_value::<IMessageStatus>(encoded).unwrap(),
            sample
        );
    }
}
