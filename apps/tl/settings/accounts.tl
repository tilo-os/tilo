/// The mail, calendar and cloud-storage accounts the workspace connected: each with the kind of
/// service it is, the address and provider it signs in at and how its last sync went, and where
/// one is added, edited, signed in again or removed. They are the workspace's own
/// (`tilo.accounts`), kept where the workspace runs with their secrets in its vault, so every
/// member reads the same accounts and no password is ever read back. A window follows the
/// record, so a change made on another device reaches it.
///
/// `kind` scopes the pane to one service's accounts: an app that keeps its own place for them
/// (Calendar's accounts) shows only the accounts that feed it, the services that reach it and
/// the calendars they hold, so a person sets one up without leaving.
template view accounts_pane(kind: Option<accounts.AccountKind> = .none) {
    state form: Bool = false
    // Why the last add failed, in the words of the service that refused it: it stands over the
    // form, which stays open, until the person tries again.
    state problem: Text = ""
    state editing: Text = ""
    state choosing: Text = ""
    state name: Text = ""
    state address: Text = ""
    state username: Text = ""
    state incoming: Text = ""
    state outgoing: Text = ""
    state password: Text = ""
    state identities: Text = ""
    state cloud_kind: Text = ""
    state cloud_name: Text = ""
    state cloud_server: Text = ""
    state cloud_username: Text = ""
    state cloud_password: Text = ""
    state cloud_share: Text = ""
    state cloud_guest: Bool = false
    state cloud_key: Bool = false
    state cloud_read_only: Bool = false
    state sign_in: Text = ""
    state sign_in_open: Text = ""
    state sign_in_prompt: Text = ""
    state sign_in_code: Text = ""
    state sign_in_item: Text = ""
    state sign_in_choices: List<accounts.MailSignIn> = []
    // An SFTP server's key, as the sign-in or the account's check answered it.
    state host_key_host: Text = ""
    state host_key_port: Int = 0
    state host_key_fingerprint: Text = ""
    state host_key_pinned: Text = ""
    state host_key_changed: Bool = false
    // The key waits on a sign-in that can trust it; a check of an account's
    // key only reads it.
    state host_key_trust: Bool = false
    let a = accounts.accounts
    // The accounts this pane shows: all of them, or the ones that feed the service it is scoped
    // to — an account's services reach further than its kind says (a mail account's calendars).
    let shown = a.accounts.filter(account -> in_scope(kind, account))
    ui.Section("Connected accounts") {
        if shown.is_empty()
            and (a.connected.is_empty() and a.connections.all(c -> c.held) or kind != .none) {
            ui.Text(
                if kind == .calendar {
                    "You have no calendar accounts yet. Add one below to bring this workspace its calendars."
                } else {
                    "You have no accounts yet. Add one below to bring this workspace its mail, calendars and files."
                },
                role: .caption,
                secondary: true,
            )
        }
        for account in shown {
            ui.ListRow(
                account.name,
                secondary: if account.kind == .mail {
                    if account.services.calendar { "Mail and Calendar" } else { "Mail" }
                } else if account.kind == .calendar {
                    "Calendar"
                } else if account.kind == .cloud { "Cloud storage" } else { "Account" },
                icon: if account.kind == .mail {
                    .mail
                } else if account.kind == .calendar { .calendar } else { .cloud },
            ) {
                trailing: {
                    let checking = account_check_word(account, a.now_ms)
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Chip(
                            if checking != "" {
                                checking
                            } else if account.status == .connected {
                                "Up to date"
                            } else if account.status == .needs-reconnect {
                                if account.words == "" {
                                    "Needs signing in again"
                                } else {
                                    "Needs signing in again: {account.words}"
                                }
                            } else if account.status == .error {
                                if account.words == "" {
                                    "Could not sync"
                                } else { "Could not sync: {account.words}" }
                            } else if account.status == .waiting {
                                "Waiting for a connection"
                            } else if account.status == .syncing {
                                "Syncing"
                            } else { "Not synced yet" },
                            tone: if account.status == .error
                                or account.status == .needs-reconnect
                                or account.paused
                                or not any_attached(account) and not account.devices.is_empty() {
                                .warning
                            } else { .neutral },
                        )
                        if account.paused {
                            ui.Chip("Paused", tone: .warning)
                        }
                        ui.MenuButton(
                            "More for {account.name}",
                            icon: .more_horizontal,
                            icon_only: true,
                        ) {
                            if account.kind == .mail {
                                if kind == .none {
                                    ui.MenuItem("Edit") {
                                        on choose: set(editing, account.id)
                                            .then(
                                                set(name, account.name),
                                            )
                                            .then(
                                                set(address, account.address),
                                            )
                                            .then(
                                                set(username, account.username),
                                            )
                                            .then(
                                                set(incoming, account.incoming),
                                            )
                                            .then(
                                                set(outgoing, account.outgoing),
                                            )
                                            .then(
                                                set(password, ""),
                                            )
                                            .then(
                                                set(identities, account.identities.join(", ")),
                                            )
                                            .then(
                                                set(form, true),
                                            )
                                    }
                                    if account.provider == "google"
                                        or account.provider == "microsoft" {
                                        ui.MenuItem(
                                            if account.provider == "google" {
                                                "Sign in again on Google's page"
                                            } else { "Sign in again on Microsoft's page" },
                                        ) {
                                            on choose: {
                                                let step = accounts.begin_sign_in(
                                                    provider: account.provider,
                                                    address: account.address,
                                                    account: account.id,
                                                    mail: true,
                                                )
                                                set(sign_in, step.id)
                                                    .then(
                                                        set(sign_in_open, step.open),
                                                    )
                                            }
                                        }
                                    } else {
                                        ui.MenuItem("Sign in again") {
                                            on choose: accounts.reconnect(account: account.id)
                                        }
                                    }
                                    ui.MenuItem("Check the server") {
                                        on choose: accounts.check(account: account.id)
                                    }
                                }
                                if account.provider == "sftp" {
                                    ui.MenuItem("Check the server's key") {
                                        on choose: {
                                            let step = accounts.check_host_key(account: account.id)
                                            set(host_key_host, step.host_key?.host ?? "")
                                                .then(
                                                    set(host_key_port, step.host_key?.port ?? 0),
                                                )
                                                .then(
                                                    set(
                                                        host_key_fingerprint,
                                                        step.host_key?.fingerprint ?? "",
                                                    ),
                                                )
                                                .then(
                                                    set(
                                                        host_key_pinned,
                                                        step.host_key?.pinned ?? "",
                                                    ),
                                                )
                                                .then(
                                                    set(
                                                        host_key_changed,
                                                        step.host_key?.changed ?? false,
                                                    ),
                                                )
                                                .then(
                                                    set(host_key_trust, false),
                                                )
                                        }
                                    }
                                }
                                if account.provider == "google" or account.provider == "icloud" {
                                    ui.MenuItem(
                                        "Use it for Calendar",
                                        checked: account.services.calendar,
                                    ) {
                                        on choose: accounts.set_services(
                                            account: account.id,
                                            mail: account.services.mail,
                                            calendar: not account.services.calendar,
                                            files: account.services.files,
                                        )
                                    }
                                }
                            }
                            if account.kind == .cloud {
                                ui.MenuItem(
                                    "Mount its files in Files",
                                    checked: account.services.files,
                                ) {
                                    on choose: accounts.set_services(
                                        account: account.id,
                                        mail: account.services.mail,
                                        calendar: account.services.calendar,
                                        files: not account.services.files,
                                    )
                                }
                                ui.MenuItem(
                                    "Keep its files in sync",
                                    checked: account.files_mode == "sync",
                                ) {
                                    on choose: accounts.set_files_mode(
                                        account: account.id,
                                        mode: "sync",
                                    )
                                }
                                if account.provider != "sftp"
                                    and account.provider != "smb"
                                    and account.provider != "ftps" {
                                    ui.MenuItem(
                                        "Import its files once",
                                        checked: account.files_mode == "import",
                                    ) {
                                        on choose: accounts
                                            .set_files_mode(
                                                account: account.id,
                                                mode: "import",
                                            )
                                            .then(
                                                engine.choose(
                                                    source: import_source(account.provider),
                                                    account: account.id,
                                                    keys: ["path:"],
                                                    only: true,
                                                ),
                                            )
                                            .then(
                                                engine.start(
                                                    source: import_source(account.provider),
                                                    account: account.id,
                                                ),
                                            )
                                    }
                                }
                                ui.MenuItem("Sync now") {
                                    on choose: accounts.sync_now(account: account.id)
                                }
                                if account.paused {
                                    ui.MenuItem("Resume sync") {
                                        on choose: accounts.resume_sync(account: account.id)
                                    }
                                } else {
                                    ui.MenuItem("Pause sync") {
                                        on choose: accounts.pause_sync(account: account.id)
                                    }
                                }
                                ui.MenuItem("Open its files in Files") {
                                    on choose: session.open_app(app: "so.tilo.file-explorer")
                                }
                            }
                            if account.kind == .calendar or account.services.calendar {
                                ui.MenuItem("Choose calendars") {
                                    on choose: accounts
                                        .discover_calendars(
                                            account: account.id,
                                        )
                                        .then(
                                            set(choosing, account.id),
                                        )
                                }
                            }
                            ui.MenuItem("Remove {account.name}") {
                                on choose: accounts.remove(account: account.id)
                            }
                        }
                    }
                }
            }
        }
        // The accounts this person connected from an app, so the app knows who they are there:
        // theirs alone, and forgotten here. They feed no service this pane is scoped to.
        if kind == .none {
            for connected in a.connected {
                ui.ListRow(
                    connected.name,
                    secondary: "{connected.label} account, connected in {app_name(device.apps.installed, connected.app)}",
                    icon: .user,
                ) {
                    trailing: {
                        ui.MenuButton(
                            "More for {connected.name}",
                            icon: .more_horizontal,
                            icon_only: true,
                        ) {
                            ui.MenuItem("Forget {connected.name}") {
                                on choose: accounts.forget_connected_account(
                                    app: connected.app,
                                    issuer: connected.issuer,
                                )
                            }
                        }
                    }
                }
            }
            // An app's connection nobody holds runs nowhere until a person holds it again: its
            // program acts as whoever holds it, and nobody else's device starts it for them.
            for connection in a.connections.filter(c -> not c.held) {
                ui.ListRow(
                    app_name(device.apps.installed, connection.app),
                    secondary: "nobody holds this connection",
                    icon: .unlink,
                ) {
                    trailing: {
                        ui.Button("Reconnect", size: .small) {
                            on press: accounts.hold_connection(app: connection.app)
                        }
                    }
                }
            }
        }
    }
    for account in shown {
        if choosing == account.id and (account.kind == .calendar or account.services.calendar) {
            ui.Section("Calendars of {account.name}") {
                ui.Text(
                    "The calendars that show in Calendar. The others keep their events out of it.",
                    role: .caption,
                    secondary: true,
                )
                if account.calendars.is_empty() {
                    ui.Text(
                        "Its server holds no calendars this workspace can show.",
                        role: .caption,
                        secondary: true,
                    )
                }
                for calendar in account.calendars {
                    ui.ListRow(
                        calendar.name,
                        secondary: if calendar.visible {
                            "Shown in Calendar"
                        } else { "Hidden from Calendar" },
                        icon: if calendar.visible { .check } else { .x },
                    ) {
                        trailing: {
                            ui.Button(
                                if calendar.visible { "Hide" } else { "Show" },
                                size: .small,
                            ) {
                                on press: accounts.set_calendars(
                                    account: account.id,
                                    calendars: account.calendars
                                        .filter(
                                            c -> if c.id == calendar.id {
                                                not calendar.visible
                                            } else { c.visible },
                                        )
                                        .map(c -> c.id),
                                )
                            }
                        }
                    }
                }
                ui.Button("Done") {
                    on press: set(choosing, "")
                }
            }
        }
    }
    ui.Section("Connect an account") {
        if problem != "" {
            ui.Banner("The account was not added", message: problem, kind: .warning)
        }
        if cloud_kind == "icloud-account" {
            ui.Text(
                "iCloud Mail and Calendar take an app-specific password. Make one on Apple's account page under Sign-In and Security, then paste it here.",
                role: .caption,
                secondary: true,
            )
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(bind: address, placeholder: "Apple ID email address", fill)
                ui.TextInput(
                    bind: password,
                    placeholder: "App-specific password",
                    secret: true,
                    fill,
                )
            }
            row(gap: .related, align: .center, wrap: true) {
                ui.Button("Cancel") {
                    on press: set(cloud_kind, "").then(set(address, "")).then(set(password, ""))
                }
                ui.Button("Add account", role: .primary) {
                    on press: {
                        let why = add_mail_account(
                            address: address,
                            displayName: address,
                            username: address,
                            incoming: "imap.mail.me.com",
                            outgoing: "smtp.mail.me.com",
                            password: password,
                            identities: [],
                            calendars: true,
                            incomingPort: .some(993),
                            outgoingPort: .some(587),
                        )
                        if why == "" {
                            set(problem, "").then(set(cloud_kind, ""))
                                .then(set(address, ""))
                                .then(set(password, ""))
                        } else {
                            set(problem, why)
                        }
                    }
                }
            }
        } else if form {
            ui.Text(
                if editing == "" {
                    "An account's password is sealed in this workspace's vault. Every member reads the account, and nobody reads its password back."
                } else {
                    "Leave the password empty to keep the one the workspace's vault holds. A changed incoming server needs the password for that server."
                },
                role: .caption,
                secondary: true,
            )
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(bind: name, placeholder: "The name shown for it, such as Work", fill)
                ui.TextInput(
                    bind: address,
                    placeholder: "The address, such as you@example.com",
                    read_only: editing != "",
                    fill,
                )
                ui.TextInput(
                    bind: username,
                    placeholder: "The sign-in name, when it is not the address",
                    fill,
                )
                ui.TextInput(
                    bind: password,
                    placeholder: "Its password or app password",
                    secret: true,
                    fill,
                )
            }
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(
                    bind: incoming,
                    placeholder: "The incoming server, such as imap.example.org:993",
                    fill,
                )
                ui.TextInput(
                    bind: outgoing,
                    placeholder: "The outgoing server, such as smtp.example.org:465",
                    fill,
                )
                ui.TextInput(
                    bind: identities,
                    placeholder: "Other names it sends as, separated by commas",
                    fill,
                )
            }
            ui.Text(
                "Servers left empty are worked out from the address. A server's port after a colon is used as written.",
                role: .caption,
                secondary: true,
            )
            ui.Button("Use a password from Passwords") {
                on press: {
                    let found = accounts.sign_ins()
                    set(sign_in_choices, found.sign_ins.filter(choice -> is_mail_login(choice)))
                }
            }
            if editing == "" and address != "" {
                row(gap: .related, align: .center, wrap: true) {
                    ui.Text(
                        "Or approve this workspace on your mail provider's own page, with no password typed here.",
                        role: .caption,
                        secondary: true,
                    )
                    ui.Text(
                        "Google asks on its own page. Connecting Mail lets Tilo read, send and delete Gmail messages; if Google denies access or the mailbox cannot be checked, nothing is saved.",
                        role: .caption,
                        secondary: true,
                    )
                    ui.Button("Sign in with Google", size: .small) {
                        on press: {
                            let step = accounts.begin_sign_in(
                                provider: "google",
                                address: address,
                                name: name,
                                mail: true,
                            )
                            set(sign_in, step.id)
                                .then(set(sign_in_open, step.open))
                                .then(
                                    set(sign_in_prompt, step.code),
                                )
                        }
                    }
                    ui.Button("Sign in with Microsoft", size: .small) {
                        on press: {
                            let step = accounts.begin_sign_in(
                                provider: "microsoft",
                                address: address,
                                name: name,
                                mail: true,
                            )
                            set(sign_in, step.id)
                                .then(set(sign_in_open, step.open))
                                .then(
                                    set(sign_in_prompt, step.code),
                                )
                        }
                    }
                }
                if sign_in != "" and cloud_kind == "" {
                    if sign_in_open != "" {
                        ui.Link(sign_in_open, label: "Open the sign-in page")
                    }
                    ui.Text(
                        if sign_in_prompt == "" {
                            "Waiting for you to approve it in your browser. The account connects once you do."
                        } else { sign_in_prompt },
                        role: .caption,
                        secondary: true,
                    )
                    ui.Button("Cancel the sign-in") {
                        on press: accounts
                            .cancel_sign_in(signIn: sign_in)
                            .then(set(sign_in, ""))
                            .then(set(sign_in_open, ""))
                            .then(set(sign_in_prompt, ""))
                    }
                }
            }
            for choice in sign_in_choices {
                ui.ListRow(
                    choice.title,
                    secondary: if choice.username == "" {
                        choice.places.join(", ")
                    } else {
                        "{choice.username} · {choice.places.join(", ")}"
                    },
                    icon: .key,
                ) {
                    trailing: {
                        ui.Button(
                            if sign_in_item == choice.id { "Chosen" } else { "Use it" },
                            size: .small,
                        ) {
                            on press: set(sign_in_item, choice.id)
                                .then(set(address, choice.title))
                                .then(
                                    set(username, choice.username),
                                )
                                .then(
                                    set(incoming, imap_place(choice.places)),
                                )
                                .then(
                                    set(outgoing, smtp_place(choice.places)),
                                )
                        }
                    }
                }
            }
            row(gap: .related, align: .center, wrap: true) {
                if sign_in_item != "" {
                    ui.Button("Add from Passwords", role: .primary) {
                        on press: {
                            let why = add_mail_from_item(
                                address: address,
                                displayName: name,
                                username: username,
                                incoming: incoming,
                                outgoing: outgoing,
                                sign_in: sign_in_item,
                            )
                            if why == "" {
                                set(problem, "").then(set(form, false))
                                    .then(set(editing, ""))
                                    .then(set(sign_in_item, ""))
                                    .then(set(sign_in_choices, []))
                                    .then(set(address, ""))
                                    .then(set(username, ""))
                                    .then(set(incoming, ""))
                                    .then(set(outgoing, ""))
                                    .then(set(password, ""))
                                    .then(set(identities, ""))
                            } else {
                                set(problem, why)
                            }
                        }
                    }
                } else {
                    ui.Button(
                        if editing == "" { "Add the account" } else { "Save the account" },
                        role: .primary,
                    ) {
                        on press: {
                            let why = add_mail_account(
                                address: address,
                                displayName: name,
                                username: username,
                                incoming: incoming,
                                outgoing: outgoing,
                                password: password,
                                identities: identities.split(",").filter(i -> i != ""),
                            )
                            if why == "" {
                                set(problem, "").then(set(form, false))
                                    .then(set(editing, ""))
                                    .then(set(name, ""))
                                    .then(set(address, ""))
                                    .then(set(username, ""))
                                    .then(set(incoming, ""))
                                    .then(set(outgoing, ""))
                                    .then(set(password, ""))
                                    .then(set(identities, ""))
                            } else {
                                set(problem, why)
                            }
                        }
                    }
                }
                ui.Button("Cancel") {
                    on press: set(form, false)
                        .then(set(editing, ""))
                        .then(set(password, ""))
                        .then(set(sign_in_item, ""))
                }
            }
        } else {
            ui.Text(
                if kind == .calendar {
                    "Calendar accounts are connected here, once, for the whole workspace."
                } else {
                    "Mail, calendars and cloud storage are connected here, once, for the whole workspace."
                },
                role: .caption,
                secondary: true,
            )
            row(gap: .related, align: .center, wrap: true) {
                if kind == .none {
                    // iCloud brings the account's mail and calendars from one Apple ID and its
                    // app-specific password, the one provider with a sign-in of its own.
                    ui.Button("iCloud", icon: .cloud) {
                        on press: set(editing, "")
                            .then(set(cloud_kind, "icloud-account"))
                            .then(set(address, ""))
                            .then(set(password, ""))
                    }
                }
                ui.Button("Connect", icon: .plus) {
                    on press: set(editing, "")
                        .then(set(name, ""))
                        .then(set(address, ""))
                        .then(set(username, ""))
                        .then(set(incoming, ""))
                        .then(set(outgoing, ""))
                        .then(set(password, ""))
                        .then(set(identities, ""))
                        .then(set(form, true))
                }
            }
            ui.MenuButton(
                if kind == .calendar { "Add a calendar account" } else { "Add an account" },
                icon: .plus,
            ) {
                if kind == .none {
                    ui.MenuItem("Email") {
                        on choose: set(editing, "")
                            .then(set(name, ""))
                            .then(set(address, ""))
                            .then(set(username, ""))
                            .then(set(incoming, ""))
                            .then(set(outgoing, ""))
                            .then(set(password, ""))
                            .then(set(identities, ""))
                            .then(set(form, true))
                    }
                }
                ui.MenuItem("Calendar server (CalDAV)") {
                    on choose: set(cloud_kind, "caldav")
                        .then(set(cloud_name, ""))
                        .then(set(cloud_server, ""))
                        .then(set(cloud_username, ""))
                        .then(set(cloud_password, ""))
                        .then(set(cloud_read_only, false))
                        .then(set(sign_in, ""))
                        .then(set(sign_in_open, ""))
                        .then(set(sign_in_prompt, ""))
                        .then(set(sign_in_code, ""))
                }
                for storage in [
                    "nextcloud",
                    "google-drive",
                    "onedrive",
                    "dropbox",
                    "icloud-drive",
                    "webdav",
                    "sftp",
                    "smb",
                    "ftps",
                ] {
                    if kind == .none or storage == "nextcloud" {
                        ui.MenuItem(
                            if storage == "nextcloud" {
                                "Nextcloud"
                            } else if storage == "google-drive" {
                                "Google Drive"
                            } else if storage == "onedrive" {
                                "OneDrive"
                            } else if storage == "dropbox" {
                                "Dropbox"
                            } else if storage == "icloud-drive" {
                                "iCloud Drive"
                            } else if storage == "sftp" {
                                "SFTP server"
                            } else if storage == "smb" {
                                "Windows share (SMB)"
                            } else if storage == "ftps" { "FTPS server" } else { "WebDAV" },
                        ) {
                            on choose: set(cloud_kind, storage)
                                .then(set(cloud_name, ""))
                                .then(set(cloud_server, ""))
                                .then(set(cloud_username, ""))
                                .then(set(cloud_password, ""))
                                .then(set(cloud_share, ""))
                                .then(set(cloud_guest, false))
                                .then(set(cloud_key, false))
                                .then(set(host_key_host, ""))
                                .then(set(host_key_port, 0))
                                .then(set(host_key_fingerprint, ""))
                                .then(set(host_key_pinned, ""))
                                .then(set(host_key_changed, false))
                                .then(set(host_key_trust, false))
                                .then(set(sign_in, ""))
                                .then(set(sign_in_open, ""))
                                .then(set(sign_in_prompt, ""))
                                .then(set(sign_in_code, ""))
                        }
                    }
                }
            }
        }
    }
    // An iCloud account's own form stands above; every other cloud kind has this one.
    if cloud_kind != "" and cloud_kind != "icloud-account" {
        ui.Section(
            if cloud_kind == "nextcloud" {
                "Connect a Nextcloud server"
            } else if cloud_kind == "google-drive" {
                "Connect Google Drive"
            } else if cloud_kind == "onedrive" {
                "Connect OneDrive"
            } else if cloud_kind == "dropbox" {
                "Connect Dropbox"
            } else if cloud_kind == "icloud-drive" {
                "Connect iCloud Drive"
            } else if cloud_kind == "caldav" {
                "Connect a calendar server"
            } else if cloud_kind == "sftp" {
                "Connect an SFTP server"
            } else if cloud_kind == "smb" {
                "Connect a Windows share"
            } else if cloud_kind == "ftps" {
                "Connect an FTPS server"
            } else { "Connect a WebDAV server" },
        ) {
            ui.Text(
                if cloud_kind == "caldav" {
                    "The server's address, its user name and its password. Its calendars show in Calendar."
                } else if cloud_kind == "webdav" {
                    "The server's address, its user name and its password. Its files mount in Files."
                } else if cloud_kind == "icloud-drive" {
                    "Your Apple ID and its password. Apple sends a verification code to your devices; iCloud Drive's files mount in Files."
                } else if cloud_kind == "nextcloud" {
                    "The server's address. Approve this workspace in the page Nextcloud opens; its files and calendars are kept."
                } else if cloud_kind == "sftp" {
                    "The server's address, your user name and your password or private key. Its files mount in Files."
                } else if cloud_kind == "smb" {
                    "The server's address, the share's name and its user name and password, or a guest share. Its files mount in Files."
                } else if cloud_kind == "ftps" {
                    "The server's address, its user name and its password. FTPS sends the password only over TLS; a plain ftp:// address is refused."
                } else {
                    "Approve this workspace in the page the provider opens. Its files mount in Files."
                },
                role: .caption,
                secondary: true,
            )
            row(gap: .related, align: .center, wrap: true) {
                if cloud_kind == "nextcloud"
                    or cloud_kind == "webdav"
                    or cloud_kind == "sftp"
                    or cloud_kind == "smb"
                    or cloud_kind == "ftps" {
                    ui.TextInput(
                        bind: cloud_server,
                        placeholder: "Server address",
                        message: if cloud_kind == "nextcloud" or cloud_kind == "webdav" {
                            "Such as https://cloud.example.org"
                        } else if cloud_kind == "sftp" {
                            "Such as ssh://files.example.org:22"
                        } else if cloud_kind == "smb" {
                            "Such as smb://files.example.org and share docs"
                        } else { "Such as ftps://files.example.org:21" },
                        fill,
                    )
                }
                if cloud_kind == "caldav" {
                    ui.TextInput(
                        bind: cloud_server,
                        placeholder: "Server address",
                        message: "Such as dav.example.org",
                        fill,
                    )
                }
                if cloud_kind == "smb" {
                    ui.TextInput(bind: cloud_share, placeholder: "The share's name", fill)
                }
                if cloud_kind == "icloud-drive"
                    or cloud_kind == "webdav"
                    or cloud_kind == "caldav"
                    or cloud_kind == "sftp"
                    or cloud_kind == "smb" and not cloud_guest
                    or cloud_kind == "ftps" {
                    ui.TextInput(
                        bind: cloud_username,
                        placeholder: if cloud_kind == "icloud-drive" {
                            "Your Apple ID"
                        } else { "The server's user name" },
                        fill,
                    )
                    ui.TextInput(
                        bind: cloud_password,
                        placeholder: if cloud_kind == "sftp" and cloud_key {
                            "Your private key, pasted"
                        } else if cloud_kind == "sftp" {
                            "Its password or private key"
                        } else { "Its password or app password" },
                        secret: true,
                        fill,
                    )
                }
                ui.TextInput(bind: cloud_name, placeholder: "The name shown for it", fill)
            }
            if cloud_kind == "smb" {
                row(gap: .related, align: .center) {
                    ui.Toggle(bind: cloud_guest)
                    ui.Text("A guest share: no password is used")
                }
            }
            if cloud_kind == "sftp" {
                row(gap: .related, align: .center) {
                    ui.Toggle(bind: cloud_key)
                    ui.Text("Sign in with a private key instead of a password")
                }
            }
            if cloud_kind == "caldav" {
                row(gap: .related, align: .center) {
                    ui.Toggle(bind: cloud_read_only)
                    ui.Text("Read only: nothing is ever written to this server")
                }
            }
            if sign_in_open == "" and sign_in_prompt == "" {
                row(gap: .related, align: .center, wrap: true) {
                    if cloud_kind == "caldav" {
                        ui.Button("Connect", role: .primary) {
                            on press: accounts
                                .add_calendar(
                                    server: cloud_server,
                                    username: cloud_username,
                                    password: cloud_password,
                                    name: cloud_name,
                                    readOnly: cloud_read_only,
                                )
                                .then(set(cloud_password, ""))
                                .then(set(cloud_kind, ""))
                        }
                    } else if cloud_kind == "nextcloud" {
                        ui.Button("Continue", role: .primary) {
                            on press: {
                                let step = accounts.begin_sign_in(
                                    provider: "nextcloud",
                                    server: cloud_server,
                                    name: cloud_name,
                                    mail: false,
                                    calendar: true,
                                    files: true,
                                )
                                set(sign_in, step.id)
                                    .then(
                                        set(sign_in_open, step.open),
                                    )
                                    .then(
                                        set(sign_in_prompt, step.code),
                                    )
                            }
                        }
                    } else {
                        ui.Button("Continue", role: .primary) {
                            on press: {
                                let step = accounts.begin_cloud_sign_in(
                                    kind: cloud_kind,
                                    name: cloud_name,
                                    server: cloud_server,
                                    username: cloud_username,
                                    password: cloud_password,
                                    share: cloud_share,
                                    guest: cloud_guest,
                                    key: cloud_key,
                                )
                                set(sign_in, step.id)
                                    .then(
                                        set(sign_in_open, step.open),
                                    )
                                    .then(
                                        set(sign_in_prompt, step.code),
                                    )
                                    .then(
                                        set(host_key_host, step.host_key?.host ?? ""),
                                    )
                                    .then(
                                        set(host_key_port, step.host_key?.port ?? 0),
                                    )
                                    .then(
                                        set(host_key_fingerprint, step.host_key?.fingerprint ?? ""),
                                    )
                                    .then(
                                        set(host_key_pinned, step.host_key?.pinned ?? ""),
                                    )
                                    .then(
                                        set(host_key_changed, step.host_key?.changed ?? false),
                                    )
                                    .then(
                                        set(
                                            host_key_trust,
                                            step.id != ""
                                                and (step.host_key?.fingerprint ?? "") != "",
                                        ),
                                    )
                                    .then(
                                        set(cloud_password, ""),
                                    )
                                    .then(
                                        set(
                                            cloud_kind,
                                            if step.id == "" { "" } else { cloud_kind },
                                        ),
                                    )
                            }
                        }
                    }
                    ui.Button("Cancel") {
                        on press: set(cloud_kind, "")
                            .then(set(sign_in, ""))
                            .then(set(sign_in_open, ""))
                            .then(set(sign_in_prompt, ""))
                            .then(set(sign_in_code, ""))
                    }
                }
            }
            if sign_in_open != "" {
                ui.Link(sign_in_open, label: "Open the sign-in page")
            }
            if sign_in != "" and host_key_fingerprint == "" {
                ui.Text(
                    if sign_in_prompt == "" {
                        "Waiting for you to approve it in your browser. Nothing more is kept until you do."
                    } else { sign_in_prompt },
                    role: .caption,
                    secondary: true,
                )
            }
            if sign_in_prompt != "" {
                row(gap: .related, align: .center, wrap: true) {
                    ui.TextInput(bind: sign_in_code, placeholder: "The code you were sent", fill)
                    ui.Button("Finish signing in", role: .primary) {
                        on press: accounts
                            .submit_sign_in_code(
                                signIn: sign_in,
                                code: sign_in_code,
                            )
                            .then(set(cloud_kind, ""))
                            .then(set(sign_in, ""))
                            .then(set(sign_in_open, ""))
                            .then(set(sign_in_prompt, ""))
                            .then(set(sign_in_code, ""))
                            .then(set(cloud_password, ""))
                    }
                }
            }
            if sign_in != "" and host_key_fingerprint == "" {
                ui.Button("Cancel the sign-in") {
                    on press: accounts
                        .cancel_sign_in(signIn: sign_in)
                        .then(set(sign_in, ""))
                        .then(set(sign_in_open, ""))
                        .then(set(sign_in_prompt, ""))
                        .then(set(sign_in_code, ""))
                }
            }
        }
    }
    if host_key_fingerprint != "" {
        ui.Card {
            if host_key_changed {
                ui.Text("This is not {host_key_host}'s key", role: .label)
                ui.Text(
                    "The key {host_key_host} presents has changed. Nothing was sent to the server.",
                    role: .body,
                )
                ui.Text("The key this account trusts", role: .caption, secondary: true)
                ui.Text(host_key_pinned, role: .code)
                ui.Text("The key the server presents now", role: .caption, secondary: true)
                ui.Text(host_key_fingerprint, role: .code)
                row(gap: .related, align: .center) {
                    ui.Button("Close") {
                        on press: set(host_key_fingerprint, "")
                            .then(set(host_key_pinned, ""))
                            .then(set(host_key_changed, false))
                            .then(set(host_key_trust, false))
                    }
                }
            } else if host_key_trust {
                ui.Text("Check that this is {host_key_host}'s key", role: .label)
                ui.Text("{host_key_host}:{host_key_port}", role: .code)
                ui.Text(host_key_fingerprint, role: .code)
                ui.Text(
                    "Compare it with the key your server's administrator gave you. Nothing is sent until you trust it.",
                    role: .caption,
                    secondary: true,
                )
                row(gap: .related, align: .center) {
                    ui.Button("Trust", role: .primary) {
                        on press: accounts
                            .trust_host_key(signIn: sign_in)
                            .then(set(cloud_kind, ""))
                            .then(set(sign_in, ""))
                            .then(set(sign_in_open, ""))
                            .then(set(sign_in_prompt, ""))
                            .then(set(sign_in_code, ""))
                            .then(set(host_key_host, ""))
                            .then(set(host_key_port, 0))
                            .then(set(host_key_fingerprint, ""))
                            .then(set(host_key_pinned, ""))
                            .then(set(host_key_changed, false))
                            .then(set(host_key_trust, false))
                    }
                    ui.Button("Cancel") {
                        on press: accounts
                            .cancel_sign_in(signIn: sign_in)
                            .then(set(cloud_kind, ""))
                            .then(set(sign_in, ""))
                            .then(set(sign_in_open, ""))
                            .then(set(sign_in_prompt, ""))
                            .then(set(sign_in_code, ""))
                            .then(set(host_key_host, ""))
                            .then(set(host_key_port, 0))
                            .then(set(host_key_fingerprint, ""))
                            .then(set(host_key_pinned, ""))
                            .then(set(host_key_changed, false))
                            .then(set(host_key_trust, false))
                    }
                }
            } else {
                ui.Text(
                    "The key {host_key_host} presents is the one this account trusts",
                    role: .label,
                )
                ui.Text("{host_key_host}:{host_key_port}", role: .code)
                ui.Text(host_key_fingerprint, role: .code)
                row(gap: .related, align: .center) {
                    ui.Button("Close") {
                        on press: set(host_key_fingerprint, "")
                            .then(set(host_key_pinned, ""))
                            .then(set(host_key_changed, false))
                            .then(set(host_key_trust, false))
                    }
                }
            }
        }
    }
}

/// Whether the pane scoped to `kind` shows `account`: every account when it is not scoped, and
/// the ones that feed the service it is scoped to. An account's kind is one thing and its
/// services another: a mail account can feed the calendar too.
fn in_scope(kind: Option<accounts.AccountKind>, account: accounts.AccountView) -> Bool {
    if let k = kind {
        account.kind == k or k == .calendar and account.services.calendar
    } else { true }
}

/// The migration source a cloud-storage account's provider names: what copies its files into
/// the workspace once.
fn import_source(provider: Text) -> Text {
    if provider == "google-drive" {
        "gdrive"
    } else if provider == "onedrive" {
        "onedrive"
    } else if provider == "dropbox" {
        "dropbox"
    } else if provider == "icloud-drive" {
        "icloud"
    } else if provider == "nextcloud" { "nextcloud" } else { "webdav" }
}

/// The incoming server a vault logins's places name, without its scheme.
fn imap_place(places: List<Text>) -> Text {
    for place in places {
        if place.starts_with("imap://") {
            return place.replace("imap://", "")
        }
    }
    ""
}

/// The outgoing server a vault login's places name, without its scheme.
fn smtp_place(places: List<Text>) -> Text {
    for place in places {
        if place.starts_with("smtp://") {
            return place.replace("smtp://", "")
        }
    }
    ""
}

/// Whether a vault login belongs to a mail account: it signs in to an `imap` server and to an
/// `smtp` one. The vault lists every login it keeps; the ones for a mail server are Mail's.
fn is_mail_login(choice: accounts.MailSignIn) -> Bool {
    imap_place(choice.places) != "" and smtp_place(choice.places) != ""
}

/// What the account's row says about a device checking it now, when that is what it says: none
/// when the rows say an ordinary status, which the pane's own words name (up to date, needs
/// signing in again, and the rest). An account only a device that is not here now has says that
/// no device can check it, rather than that nothing ever synced it, and one a device here checks
/// names that device and how long ago it did.
fn account_check_word(a: accounts.AccountView, now: Int) -> Text {
    // The devices here now are the only ones this window can tell anything about: with none
    // read, the account is shown as its row last said rather than as one no device has.
    if a.devices.is_empty() or device.devices.devices.is_empty() {
        return ""
    }
    if not any_attached(a) {
        return "No device can check it right now"
    }
    if any_checking(a) {
        return "Checking it now…"
    }
    if a.status == .connected {
        if let row = newest_live_check(a) {
            let seconds = (now - row.checked_ms) / 1000
            let label = checked_device_label(row.device)
            let when = std.ago(seconds)
            return "Checked by {label} {when}"
        }
    }
    ""
}

/// Whether any device that reported still has the account set up.
fn any_attached(a: accounts.AccountView) -> Bool {
    a.devices.any(d -> d.attached)
}

/// Whether a device that has the account is checking it now.
fn any_checking(a: accounts.AccountView) -> Bool {
    a.devices.any(d -> d.attached and d.checking)
}

/// The newest check an attached device that is online now made of `a`, when one did.
fn newest_live_check(a: accounts.AccountView) -> Option<accounts.AccountDevice> {
    a.devices
        .filter(d -> d.attached and d.checked_ms > 0 and d.online)
        .sort_by(d -> d.checked_ms, desc)
        .first()
}

/// What the device `key` is called, or the start of its key when the person's devices do not
/// name it here.
fn checked_device_label(key: Text) -> Text {
    device.devices.devices.find(d -> d.id == key)?.label ?? key.slice(0, 8)
}

/// Adds the account the form holds, answering "" once its server took it and, when it did not,
/// why in the service's own words: the pane says the reason and keeps the form open to try
/// again, where its server can be named.
action add_mail_account(
    address: Text,
    displayName: Text,
    username: Text,
    incoming: Text,
    outgoing: Text,
    password: Text,
    identities: List<Text>,
    calendars: Bool = false,
    incomingPort: Option<Int> = .none,
    outgoingPort: Option<Int> = .none,
) -> Text {
    match try accounts.add_mail(
        address: address,
        displayName: displayName,
        username: if username == "" { .none } else { .some(username) },
        incomingHost: incoming,
        incomingPort: incomingPort,
        outgoingHost: outgoing,
        outgoingPort: outgoingPort,
        password: password,
        identities: identities,
        services: if calendars {
            .some(accounts.AccountServices(mail: true, calendar: true, files: false))
        } else {
            .none
        },
    ) {
        .ok => "",
        .err(why) => why,
    }
}

/// Adds the account the form holds from the vault item its sign-in names, answering "" once its
/// server took it and, when it did not, why in the service's own words.
action add_mail_from_item(
    address: Text,
    displayName: Text,
    username: Text,
    incoming: Text,
    outgoing: Text,
    sign_in: Text,
) -> Text {
    match try accounts.add_mail_with_item(
        address: address,
        displayName: displayName,
        username: if username == "" { .none } else { .some(username) },
        incomingHost: incoming,
        outgoingHost: outgoing,
        password: sign_in,
    ) {
        .ok => "",
        .err(why) => why,
    }
}
