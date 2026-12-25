//! Follow the selected sections through each real request, independently of
//! the smaller subset that can establish a durable fact.
use super::*;

const PERSON: &str = "Dove Birch";
const MAIL: &str = "Bluebird envelope";
const MESSAGE: &str = "Cedar invitation";
const EVENT: &str = "Greenhouse demonstration";
const PROJECT: &str = "Swallowtail Typesetter";
const DOMAIN: &str = "printshop.example";
const TOOL: &str = "Stencil Kit";
const REMINDER: &str = "Collect the blue rollers";

fn workshop(include_correspondence: bool) -> Value {
    let mut enabled = vec![
        "profile",
        "notes",
        "files",
        "calendar",
        "apps",
        "browsing",
        "reminders",
    ];
    if include_correspondence {
        enabled.extend(["contacts", "messages", "mail"]);
    }
    scan(
        &enabled,
        &json!({
            "profile":{"fullName":"Clover Dale","longitudinalReport":"Omitted aggregate","companySignals":"Omitted aggregate"},
            "contacts":[{"name":PERSON,"jobTitle":"Printer"}],
            "mail":[{"sender":"Linen Press","mailbox":"Inbox","body":MAIL,"dateIso":"2025-11-27T13:00:00Z"}],
            "messages":[{"contactName":"Oak Shop","service":"Messages","lastMessageIso":"2025-11-27T14:00:00Z","recentSnippets":[MESSAGE]}],
            "calendar":{"events":[{"title":EVENT,"startIso":"2025-12-01T10:00:00Z"}]},
            "files":[{"name":PROJECT,"kind":"git-repo","stack":["Lua"]}],
            "apps":{"apps":[{"name":TOOL,"minutes30d":42},{"name":UNUSED,"installed":true}]},
            "notes":[{"title":"Cabinet","modifiedIso":"2025-11-27T11:00:00Z","excerpt":LINE,"origin":"appleNotes"}],
            "reminders":[{"title":REMINDER}],
            "browsing":{"topDomains":[{"domain":DOMAIN,"visitCount":7}]}
        }),
    )
}

fn check_inputs(correspondence: bool) {
    host::run(move |host| async move {
        let (owner, script) = setup(&host).await;
        output(
            &script,
            &json!({"facts":[{"text":LINE,"sourceRefs":["src:note-001"]}]}),
        );
        call(
            &owner,
            context::target(context::SYNC),
            workshop(correspondence),
        )
        .await;
        reviewed(&host).await;
        let requests = script.asked();
        assert_eq!(requests.len(), 7);
        let shard = |stage: &str| {
            let call = requests[..3]
                .iter()
                .find(|c| words(&c.request, Role::System).contains(stage))
                .unwrap();
            words(&call.request, Role::User)
        };
        let people = shard("Stage 2A");
        let projects = shard("Stage 2B");
        let goals = shard("Stage 2C");
        let (raw, master) = people
            .split_once("## Verified Knowledge Graph Entity Master")
            .unwrap();
        assert!(master.contains("**Clover Dale**"));
        assert_eq!(raw.contains(PERSON), correspondence);
        for text in [raw, goals.as_str()] {
            assert_eq!(text.contains(MESSAGE), correspondence);
            assert_eq!(text.contains(MAIL), correspondence);
            assert!(text.contains(EVENT));
        }
        assert!(goals.contains(LINE) && goals.contains(PROJECT));
        for marker in [PROJECT, TOOL, DOMAIN] {
            assert!(projects.contains(marker), "{marker}");
        }
        for (index, call) in requests.iter().enumerate() {
            let text = words(&call.request, Role::User);
            assert!(!text.contains(UNUSED) && !text.contains("Omitted aggregate"));
            if !correspondence || index >= 3 {
                for marker in [PERSON, MESSAGE, MAIL] {
                    assert_eq!(
                        text.contains(marker),
                        correspondence,
                        "request {index}: {marker}"
                    );
                }
            }
            if index >= 3 {
                for marker in ["Clover Dale", EVENT, LINE, PROJECT, TOOL, DOMAIN, REMINDER] {
                    assert!(text.contains(marker), "request {index}: {marker}");
                }
            }
        }
        let kept = facts(&owner).await;
        assert_eq!(kept.facts.len(), 1);
        assert_eq!(kept.facts[0].text, LINE);
        close(owner).await;
    });
}

#[test]
fn selected_contacts_and_conversations_reach_classification_graph_and_planning() {
    check_inputs(true);
}

#[test]
fn the_same_scan_without_correspondence_keeps_it_out_of_every_request() {
    check_inputs(false);
}
