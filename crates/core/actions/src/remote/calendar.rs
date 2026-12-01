//! Calendar accounts contract under `so.tilo.calendar` (`calendar.accounts`).

remote_target!(tilo_app_id::apps::CALENDAR, "calendar.accounts");

pub const LIST: &str = "list";
pub const ADD: &str = "add";
pub const REMOVE: &str = "remove";
pub const SYNC: &str = "sync";
pub const ENTRIES: &str = "entries";
pub const FREE: &str = "free";
pub const ADD_INVITATION: &str = "add-invitation";
pub const SET_CATEGORIES: &str = "set-categories";
pub const CONNECT: &str = "connect";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ActionAddress;

    #[test]
    fn calendar_targets_address_the_calendar_accounts_resource() {
        for action in [
            LIST,
            ADD,
            REMOVE,
            SYNC,
            ENTRIES,
            FREE,
            ADD_INVITATION,
            SET_CATEGORIES,
            CONNECT,
        ] {
            let aimed = target(action);
            assert_eq!(aimed.provider, "so.tilo.calendar");
            assert_eq!(
                aimed.address,
                ActionAddress::new("calendar.accounts", action)
            );
        }
    }
}
