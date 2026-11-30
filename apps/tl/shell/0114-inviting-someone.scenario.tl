/// Inviting someone into the workspace in front: the part a link brings them in at, the link
/// made at it and the invitations that still work.
scenario "inviting someone" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "invite"))
    stage(
        device.invite_sheet,
        device.InviteSheet(
            open: true,
            may_invite: true,
            roles: [
                device.InviteRole(
                    key: "viewer",
                    label: "Viewer",
                    brings: "Reads what is shared with them",
                ),
                device.InviteRole(
                    key: "editor",
                    label: "Editor",
                    brings: "Writes and shares what they open",
                ),
                device.InviteRole(
                    key: "owner",
                    label: "Owner",
                    brings: "Runs the workspace with you",
                ),
            ],
            role: "editor",
            role_at: 1,
            brings: "Writes and shares what they open",
            asks_whose: true,
            people: [
                device.InvitePerson(key: "mia", name: "Mia Clayton"),
                device.InvitePerson(key: "sam", name: "Sam Okafor"),
            ],
            recipient: "mia",
            whose_at: 0,
            shown: .some(
                device.InviteLink(
                    invite: "i-3f2",
                    link: "tilo.sh/j/7c3f9a",
                    link_label: "Link",
                    lasts: "Works for seven days",
                    copy: "Copy link",
                    revoke: "Take the link back",
                    alt: "Let Mia scan a code instead",
                ),
            ),
            pending: [
                device.InvitePending(
                    key: "i-2a1",
                    title: "Link for anyone",
                    whose: "Anyone with the link",
                    lasts: "Expires tomorrow",
                    revoke: "Take back",
                ),
            ],
            words: device.InviteWords(
                title: "Invite people",
                description: "Bring someone into Studio",
                close: "Close",
                refusal: "Only the workspace's owners can invite people",
                role_label: "They join as",
                for_label: "For",
                anyone: "Anyone with the link",
                create: "Make a link",
                create_another: "Make another link",
                pending_title: "Invitations that still work",
            ),
        ),
    )
}
