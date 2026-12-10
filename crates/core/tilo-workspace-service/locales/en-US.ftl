tilo-servers-ask-operation = Ask a server to do something
tilo-servers-set-floor-key = Set its rollback floor key
tilo-servers-answer-operation = Keep what a server answered

## Actions

tilo-servers = Servers
tilo-servers-enroll-server = Add server
tilo-servers-plan-machine = Plan a machine that is not installed yet
tilo-servers-begin-install = Its machine enrolled and is installing
tilo-servers-answer-machine-choice = Answer a question its machine asked
tilo-servers-finish-install = Its machine finished installing
tilo-servers-sign-listing = Keep which of the person's devices listed a server
tilo-servers-rename-server = Rename server
tilo-servers-hand-planned-workspace = Hand a server a workspace its plan names
tilo-servers-set-keeping = Keep a workspace or not
tilo-servers-set-appetite = Set what it offers
tilo-servers-set-kept-bytes = Set how many bytes of kept content it keeps for each workspace
tilo-servers-set-updates = Set the updates a server follows
tilo-servers-set-relay-url = Say where its packet relay is reached
tilo-servers-set-web = Set whether it serves its web UI
tilo-servers-set-maintenance-window = Set maintenance window
tilo-servers-set-unlock-policy = Set how it unlocks
tilo-servers-set-hostname = Set its hostname
tilo-servers-use-disk = Use a drive
tilo-servers-release-disk = Stop using a drive
tilo-servers-set-interface = Set up a network interface
tilo-servers-release-interface = Stop configuring a network interface
tilo-servers-report-device-config = Say what its machine applied
tilo-servers-retire-server = Retire server
tilo-servers-request-agent-key = Ask the person's root for a key for one of its agents
tilo-servers-certify-agent-key = Keep the root's certificate for an agent's key
tilo-region = Region and formats
tilo-region-set-formats = Set date, time and number formats
tilo-region-choose-zone = Choose a time zone
tilo-region-browser-zone = Keep the browser's time zone
tilo-servers-ask-retirement = Ask a server to retire
# The name a person's own workspace gets when they do not name it, read in
# their language when they found it.
workspace-default-name = My workspace
# The app a notice the host itself raises is shown under.
shell-app-name = Tilo
# The notice a person reads when a workspace they made is kept on the device
# that made it and did not reach their server: what they have, and why it is
# not there yet.
workspace-not-placed-title = { $name } is only on this device
workspace-not-placed-body = Placing it at your server did not finish: { $why }. The workspace is here, with everything in it.
# The notice a person reads when their workspace did reach their server and their list of
# workspaces does not say so: their other devices cannot find it there yet.
workspace-not-listed-title = Your list does not say where { $name } is
workspace-not-listed-body = It is on your server, and your other devices will not find it there until your list names it.
# Why a person's own workspace takes no one else.
workspace-own-takes-no-one = This is your own workspace. To work with someone, start a shared workspace.
# Why a person's own workspace was not handed to a server another person's root certifies.
workspace-kept-by-persons-devices = { $server } belongs to { $person }. Your own workspace can only be kept on your devices.
workspace-kept-by-persons-devices-unnamed = { $server } belongs to someone else. Your own workspace can only be kept on your devices.
# Said when a person takes a site their root vouched for out of their own workspace: their word
# for it goes too.
workspace-word-taken-back = { $server } no longer keeps your own workspace. Add it again from one of your devices to have it keep it.
# Said when a person signs in again on a server they took back their word for, and the word their
# device gives is dated no later than the one they took back: their device's clock is behind.
workspace-word-not-later = This server can't keep your own workspace again yet: your device's clock is behind the time you took it back. Set the clock right, then sign in again.
# Said when a person signs in again on a server they took out of their own workspace: signing in
# never undoes that, adding the server again does.
workspace-site-removed = You removed this server from your own workspace. Add it again from one of your devices to have it keep it.
# Said while a server a person takes out of a workspace still hands what it keeps on to the
# workspace's other devices: it is taken out once it has, or at once if they choose Delete now.
workspace-server-handing-on = { $server } is still handing what it keeps on to your other devices, and is taken out once it has. Choose Delete now to take it out without waiting: what only it keeps is then lost.
# What a person reads when a workspace that is here does not open: it failed, and is neither
# missing nor someone else's. Its record's own error names a file and a version no person can act
# on, so it is logged and not shown.
workspace-did-not-open = The workspace did not open: its data on this device can't be read.
# What a person reads when a workspace they are deleting changed hands while it was being
# deleted: what this host keeps of it is its new owner's to delete, and no machine of it is left
# on this host.
workspace-changed-hands = The workspace changed hands while it was being deleted. What this host keeps of it is its new owner's to delete. No machine of it is left on this host.

# Said in an app's window when the workspace refuses what the app wrote by itself
# (a trigger, an update of its records) because a member took back the
# permission installing it gave, or whoever installed it can't reach its records
# now: it keeps nothing until an owner installs it again.
app-records-taken-back = { $app } stopped: it may no longer keep its own records in this workspace. Someone took that permission back, or whoever installed it can't reach those records now. An owner of this workspace can give it back by installing { $app }.
# Said in the window of a development build (one a developer runs with `tilolang run`) when
# it writes its records by itself: a development build is never given its own records.
app-records-dev-build = { $app } is a development build here, and a development build keeps no records of its own. Install { $app } from its package file to keep them.
# Said when a package file would replace an app the workspace runs but another key signed it:
# whoever holds that key made a different app under the same name. $key and $installed are
# the short fingerprints of the file's key and of the installed app's key.
app-install-other-publisher = This { $app } is signed with another key ({ $key }) than the { $app } installed here ({ $installed }), so it is a different app with the same name. To use it instead, uninstall { $app } first.
app-records-not-installed = { $app } isn't installed in this workspace, so it can't keep records here. Install { $app } in the workspace to use it.

# Said where an app opens when the workspace runs no version of it and opening it could not
# add it there: adding apps to the workspace is up to its owners.
app-open-not-added = { $app } isn't in this workspace yet, and only its owners can add apps here. Ask an owner to add { $app }.
app-import-not-added = { $app } isn't in this workspace yet, so what it kept on this device stays here until it's added. Ask an owner to add { $app }.

# Asked of a person when their device starts and finds files their apps kept for a workspace
# shared with others that doesn't run those apps yet: their yes adds them and moves the files in.
app-import-offer = This device has files from { $apps } for this workspace, which doesn't have { $apps } yet. Add { $apps } here and move the files in?
app-import-offered = { $app } isn't in this workspace yet, so what it kept on this device stays here until you add it.

# Why a person's own model gave no answer to work done for them, said where
# they read it, with what they can do about it.
model-none-linked = No model is linked for this kind of work. Choose one in Settings, under Agent models.
model-choice-unusable = { $model } from { $provider } can no longer be used. Choose another model in Settings.
model-choice-gone = { $model } can no longer be used. Choose another model in Settings.
model-no-key = { $provider } has no API key here yet. Add it in Settings.
model-signed-out = { $provider } needs you to sign in again. Sign in to it in Settings, under Model providers.
model-key-refused = { $provider } did not accept your API key. Check the key, or use another key for { $provider }.
model-key-not-allowed = { $provider } does not let your API key do this. Check what the key may do at { $provider }, or use another key.
model-key-no-credit = The account of your { $provider } key has no credit left. Add credit at { $provider }, or use another key.
model-address-refused = { $provider } is at an address that cannot be reached from here.
model-device-offline = { $device } is offline, so its model cannot answer. Choose another model in Settings, under Agent models.
model-settings-unreadable = Your model settings could not be read. Try again in a moment.
model-cannot-take-picture = { $model } does not read pictures. Choose a model that does in Settings.
model-cannot-take-tools = { $model } cannot use tools. Choose a model that supports tools in Settings.
model-workspace-refuses = This workspace does not let its content go to { $provider }.
model-day-limit = { $agent } has used today's { $limit }. Raise its limit to let it go on.
model-timed-out = The model didn't answer in time.
model-cancelled = The model call was stopped.
model-truncated = The model's answer was cut off.
model-refused = The model declined this request.
model-context-limit = The conversation is longer than the model can take. Choose a model with more room in Settings, under Agent models.
model-rate-limited = The model is busy right now. Try again in a moment.
model-unsupported = The model cannot do this. Choose another model in Settings, under Agent models.
model-nothing-to-work-with = No model is linked for this workspace's agents. Choose one in Settings, under Agent models.
tilo-devices = Your devices
tilo-devices-keep-device = Keep a device of the person's
tilo-devices-keep-fact = Keep what a device says of itself
tilo-devices-keep-wifi = Keep a Wi-Fi passphrase
tilo-devices-say-session = Say how your session on a device stands
tilo-devices-allow-unlock = Let a device unlock its disk
tilo-devices-refuse-unlock = Refuse a device unlocking its disk
tilo-devices-wake-device = Wake a device
tilo-devices-wake-sent = Say a device sent the signal that wakes another
tilo-devices-ask-input = Ask to use another device with this keyboard and pointer
tilo-devices-grant-input = Let another device drive this one
tilo-devices-end-input = Stop using a device with another keyboard and pointer
tilo-devices-show-notice = Show a notification on your other devices
tilo-devices-answer-notice = Answer a notification shown from another device
tilo-devices-retire-notice = Take a notification off your other devices
tilo-devices-offer-continuity = Offer the app this device has in front to your other devices
tilo-devices-withdraw-page = Stop offering this page on your other devices
tilo-devices-answer-continuity = Take an app offered from another device, or put it away
tilo-devices-show-window-on-device = Show a window on another of your devices
tilo-devices-woke = Say a device is awake again
tilo-devices-ask-tether = Ask a phone to share its connection
tilo-devices-answer-tether = Say whether a phone shares its connection
tilo-devices-tether-joined = Say whether a device joined a phone's hotspot
tilo-devices-end-tether = Stop sharing a phone's connection
tilo-devices-ask-remote-use = Ask to use another device's camera, microphone, scanner or game controller
tilo-devices-answer-remote-use = Say whether another device may use this one's camera, microphone, scanner or game controller
tilo-devices-renew-remote-use = Keep using another device's camera, microphone or scanner
tilo-devices-end-remote-use = Stop using another device's camera, microphone, scanner or game controller
tilo-devices-move-accessory = Move a Bluetooth accessory to another device
tilo-devices-accessory-ready = Say whether a device holds an accessory's pairing
tilo-devices-accessory-released = Say a device let go of an accessory
tilo-devices-accessory-taken = Say a device connected an accessory
tilo-devices-give-up-move = Give up moving an accessory
tilo-devices-name-device = Rename a device
tilo-devices-add-nearby-device = Add a device beside this one, under the name you give it
tilo-devices-keep-nearby-device = Keep the certificate a device added beside another wrote
tilo-devices-keep-agent = Keep the agent a device runs
tilo-devices-revoke-device = Mark a device taken back
tilo-devices-say-speaker-endpoints = Say the outputs and microphones a device offers to speaker groups
tilo-devices-lead-speaker-group = Keep the group a device leads, with its speakers and their roles
tilo-devices-drop-speaker-group = Forget a group a device led
tilo-devices-consent-speaker-group = Say what a device agreed to of another device's group
tilo-devices-withdraw-speaker-group = Take back what a device agreed to of another device's group
tilo-devices-offer-speaker-playback = Offer a group's playback to one of its member devices
tilo-devices-admit-speaker-playback = Admit a group's playback on a member device
tilo-devices-refuse-speaker-playback = Refuse a group's playback on a member device
tilo-devices-stop-speaker-playback = End a group's playback
tilo-device-answers = Your answers about your devices
tilo-device-answers-answer = Keep what an app may use on a device
tilo-device-answers-take-back = Take back what an app may use on a device

# What a turn says it is doing, as the person reads it on its reply: the model that plans it
# before anything is done, then one line per step, what is being done and what app it is about.
agent-plan-model = Planning with { $model } from { $provider }.
agent-step-searching = Searching the web for “{ $what }”…
agent-step-reading = Reading { $what }…
agent-step-editing = Editing { $what }…
agent-step-exploring = Looking at what { $what } can do…

## Receivers that are not the person's devices

airdrop-error-unavailable = AirDrop requires file-transfer permission and current Files access.
airdrop-error-source = AirDrop accepts one readable regular file up to 16 MiB.
airdrop-error-busy = Another AirDrop attempt is still running. Cancel it before starting another.
airdrop-error-failed = AirDrop transfer failed. Verify the receiver again before a new attempt.
airdrop-error-declined = AirDrop transfer was cancelled before sending.

device-agents-not-accepted = This device doesn’t accept agents from your other devices. Turn on “Accept agents from my other devices” in its Settings, under Devices.

admit-not-permitted = You can’t invite people to this workspace. Its owner or an administrator can let you add members.
admit-above-role = You can invite people at your own role or below, and { $role } is above yours.
invitation-issuer-admits-no-more = The person who invited you can no longer let people in at this role. Ask them for a new invitation.

task-programs-resource = Task programs
task-programs-run = Run a program
task-programs-run-detail = Runs a program as a step of the task, and answers what it read or changed.
tilo-membership = Membership
tilo-membership-keep-role = Keep a member's role
tilo-ownership = Ownership
tilo-ownership-relabel = Label the workspace
tilo-ownership-run-unattended = Let keys run commands in its machine unasked, or stop them
tilo-host-blocked = Blocked devices and people
tilo-host-blocked-block-device = Block a device
tilo-host-blocked-unblock-device = Stop blocking a device
tilo-host-blocked-block-user = Block a person and all their devices
tilo-host-blocked-unblock-user = Stop blocking a person
tilo-accounts-connected = Connected accounts
tilo-accounts-connected-keep = Keep a connected account
tilo-accounts-connected-forget = Forget a connected account

## Workspace vault
passwords-workspace-vault = Workspace vault
passwords-workspace-vault-keep-sealed = Save encrypted vault entry
passwords-workspace-vault-import-sealed = Import encrypted vault entry
passwords-workspace-vault-remove-sealed = Delete encrypted vault entry
passwords-workspace-vault-keep-uses = Record where an entry was used
# A vault read asked for someone this device does not act for: another member's shortcut run,
# or the person a device certified again for names now.
vault-device-of-another-member = This device is another member's in this workspace, so it doesn't use the workspace's passwords for you. Use one of your own devices.
browser-environment = Workspace computer settings


tilo-servers-floor = Rollback floor
tilo-servers-floor-set-floor-key = Set the floor key
tilo-servers-floor-request-floor-advance = Ask to raise the floor
tilo-servers-floor-approve-floor-advance = Approve raising the floor
tilo-servers-floor-refuse-floor-advance = Refuse raising the floor
tilo-servers-removals = Servers being removed
tilo-servers-removals-begin-removal = Remove a server once it handed on what it keeps
tilo-servers-removals-end-removal = End a server's removal

# What a person's assistant tells them: kept by the host that keeps the person's workspace.
tilo-telling-tell = Tell the person
tilo-telling-list = What was told
tilo-telling-acknowledge = Say a thing was seen
tilo-telling-insist = Mark as not to be missed
tilo-telling-since-you-left = What happened while they were away
founding-create-question = Make the workspace “{ $name }” that { $device } asked for?
# A workspace's governance, and the host keeping it, as they are listed.
tilo-workspace-invite = Invite
tilo-workspace-invitation-list = List invitations
tilo-workspace-invitation-cancel = Cancel invitation
tilo-workspace-member-add = Admit a person
tilo-workspace-remove-member = Remove member
tilo-workspace-role = Change role
tilo-workspace-remove = Remove member
tilo-workspace-ban = Ban
tilo-workspace-wait-list-list = List the wait list
tilo-workspace-wait-list-remove = Take an address off the wait list
tilo-workspace-wait-list-mail = Mail an invitation to an address on the wait list
tilo-workspace-server-list = List the servers keeping it
tilo-workspace-server-add = Have another server keep it
tilo-workspace-server-remove = Have a server keep it no more
tilo-workspace-server-move = Move it to another server
tilo-workspace-copies-set = Choose how many copies it keeps
tilo-workspace-content-held = Count the content still only on members' devices
tilo-workspace-content-policy = What members may post here
tilo-workspace-content-set-policy = Set what members may post here
tilo-workspace-content-refused = The content this server stopped keeping, and why
tilo-workspace-copies-read = List the devices keeping it
tilo-workspace-rename = Rename the workspace
tilo-workspace-member-name = Set your name
tilo-workspace-set-device-work = Run your work on a device or not
tilo-workspace-unban = Unban
tilo-workspace-delegate-connection = Let an app keep your connection
tilo-workspace-call = Moderate a call
tilo-workspace-publish = Make public
tilo-workspace-unpublish = Make private
tilo-workspace-publication = Public listing
tilo-workspace-install-app = Run a version of an app
tilo-workspace-upload-app-file = Hand the workspace an app version's package
tilo-workspace-app-offers = The apps the registries offer
tilo-workspace-trust-list = List the attestors this workspace trusts
tilo-workspace-trust-revoked = List the publisher keys this workspace refuses
tilo-workspace-trust-add = Trust an attestor
tilo-workspace-trust-remove = Stop trusting an attestor
tilo-workspace-trust-revoke = Refuse a publisher
tilo-workspace-registry-list = List the registries this workspace fetches apps from
tilo-workspace-registry-add = Add a registry
tilo-workspace-registry-remove = Remove a registry
tilo-workspace-registry-enable = Read a registry
tilo-workspace-registry-disable = Stop reading a registry
tilo-workspace-registry-channel = Choose a registry's release channel
tilo-workspace-uninstall-app = Let everyone run their own version of an app
tilo-workspace-app-pin = Keep this version
tilo-workspace-app-unpin = Let the app be updated
tilo-workspace-app-earlier = List the versions this workspace ran before
tilo-workspace-key-revoke = Revoke a key
tilo-workspace-webhook-list = List the webhooks this key registered
tilo-workspace-webhook-create = Register a webhook
tilo-workspace-webhook-delete = Stop a webhook this key registered
tilo-workspace-workspace-fetch-grant = Grant your page the host's fetch proxy token
tilo-workspace-grant-revoke = Revoke a grant
tilo-workspace-reading-grant = Let read
tilo-workspace-reading-revoke = Stop reading
tilo-workspace-file-share = Share a file or folder
tilo-workspace-server-rename = Rename a server
tilo-workspace-server-keep = Choose whether a server keeps a workspace
tilo-workspace-server-retire = Take a server out of service
tilo-host-workspace-create = Create workspace
tilo-host-workspace-create-own = Create your own workspace
tilo-host-workspace-delete = Delete your workspace
tilo-host-workspace-branch-own = Branch your workspace
tilo-host-workspace-list = List workspaces
tilo-host-identity-revocations = List revoked devices
tilo-host-host-block = Block a device or a person on this host
tilo-host-host-unblock = Stop blocking a device or a person on this host
tilo-host-workspace-enter = Enter workspace
tilo-host-workspace-host = Serve a workspace another host hands over
tilo-host-workspace-unhost = Stop serving a workspace another host handed over
tilo-host-workspace-host-frames = Take in a workspace's frames from a device keeping it
tilo-host-machine-plan = Plan a machine
tilo-host-machine-list = List the machines you planned
tilo-host-machine-show = Show a machine you planned
tilo-host-machine-servers = List your servers
tilo-host-machine-admit = Take a planned machine in
tilo-host-server-admit = Take a server into your servers
tilo-host-machine-keep-recovery-key = Keep this machine's disk recovery key
tilo-host-machine-recovery-keys = Read your machines' disk recovery keys
tilo-host-web-serve = Serve this server's web UI
# What a workspace's agents learned about its people, as a turn's tools name them.
tilo-learned-resource = What was learned
tilo-learned-list = What was learned
tilo-learned-learn = Keep a fact
tilo-learned-correct = Correct a fact
tilo-learned-forget = Forget a fact
tilo-workspace-offers = Records offered to this workspace
tilo-workspace-offers-offer-record = Offer a record
tilo-workspace-offers-withdraw-offer = Withdraw an offer
tilo-workspace-offers-answer-offer = Accept or decline an offer
tilo-workspace-offers-settle-offer = Clear an answered offer
# A session's shell, opened for this device from the workspace that keeps it.
so-tilo-terminal-open-terminal = Open on a terminal
tilo-backups-plans = Backup plans
tilo-backups-plans-make-plan = Set up a backup
tilo-backups-plans-set-place = Change where a backup is kept
tilo-backups-plans-set-schedule = Change how often a backup runs
tilo-backups-plans-set-retention = Change how long runs are kept
tilo-backups-plans-keep-more = Keep one more run
tilo-backups-plans-keep-fewer = Keep one fewer run
tilo-backups-plans-set-sources = Change what a backup keeps
tilo-backups-plans-rename-plan = Rename a backup
tilo-backups-plans-pause-plan = Pause or resume a backup
tilo-backups-plans-remove-plan = Remove a backup
tilo-backups-plans-back-up-now = Back up now
tilo-backups-plans-verify-now = Check a backup
tilo-backups-plans-restore-run = Restore a run
tilo-backups-plans-browse-run = Look inside a run
tilo-backups-plans-browsed = A run was read back
tilo-backups-plans-restore-ended = A restore ended
tilo-backups-plans-stop-work = Stop a backup's work
tilo-backups-plans-work-began = A device began a backup's work
tilo-backups-plans-work-moved = A backup's work got further
tilo-backups-plans-place-missed = A device could not reach the backup's place
tilo-backups-plans-work-ended = A backup's work ended
tilo-backups-plans-scheduled = A backup's next run was worked out
tilo-backups-plans-verify-ended = A check ended
tilo-backups-plans-key-made = A backup's key was made and sealed to the owners
tilo-backups-plans-run-kept = A run was kept
tilo-backups-plans-runs-held = The runs a backup holds were counted
tilo-backups-plans-work-failed = A backup's work failed
tilo-backups-plans-verified = A run was checked

# What a person reads in a window's bar when the workspace does not keep a change of theirs:
# what happened, and what they can do about it.
store-refused-undeclared = This version of the app can't save this change. Update or reinstall the app, then try again.
store-refused-not-permitted = You don't have permission to make this change here. Ask a workspace owner for access.
# Taking back, or bringing back, a change another member made, which only they or a moderator may.
store-refused-not-your-step = You can only undo your own changes here.
store-refused-uncalled = This change names an action its record doesn't hold, so it wasn't kept. Try again.
store-refused-unplaced = This change didn't fit the record it was for, so it wasn't kept. Try again.
# A change of a development build another device made: $app is the app's name, $device the
# fingerprint of the key of the device that built it.
store-refused-dev-build = This { $app } is a development build made on the device { $device }. Only that device can install, change or restore it.

# Validation and admission messages for assistant profiles and workspace switching.
profile-name-empty = Give the profile a name.
profile-name-too-long = Profile name is too long.
profile-name-single-line = Profile name must be one line of text.
profile-workspace-invalid = That is not a valid workspace.
profile-workspace-not-member = You are not a member of that workspace on this server.
profile-id-invalid = That is not a valid assistant profile.
profile-limit-reached = You have reached the maximum number of profiles.
profile-already-exists = That profile already exists.
profile-not-found = No assistant profile matches that selection.
profile-default-cannot-rename = The default profile cannot be renamed.
profile-default-cannot-delete = The default profile cannot be removed.
profile-store-too-large = Your assistant profiles exceed the storage limit.
profile-store-full = Your assistant profiles are full.
profile-binding-workspace-invalid = A workspace binding is not valid.
profile-binding-profile-invalid = A profile binding is not valid.

workspace-admit-person-device-only = Only a person's device may enter a workspace this way.
workspace-admit-not-member = This person is not a member of the workspace.

# A write of what only the person reads, and the keys it needs: this device
# can never read them, it waits for another device of theirs to confirm it,
# or that device did not confirm it in time.
keys-outside = This device can't read this workspace's private records.
keys-confirming = Waiting for your other device to confirm this one
keys-unconfirmed = Your other device didn't confirm this one in time, so this device can't read this workspace's private records yet. Open Tilo on your other device, then try again.

# The verbs of the workspace's activity provider (tilo.activity), read as the host names a
# provider's actions: <app>-<action>.
tilo-activity-summary = Read workspace activity summary
tilo-activity-explain = Explain recent activity decisions
tilo-activity-ambient = Read ambient workspace activity

# A package file whose signature is not its publisher's, or carries none: the version is not
# recorded, and the next step is to get the package again from its publisher.
app-package-signature = This package's signature doesn't match its publisher's key. Get it again from its publisher.
app-package-unsigned = This package is not signed by a publisher. Get it again from its publisher.

# A package file that is not the root the workspace recorded, or whose publisher is not the one
# the release names: the version is not recorded. The keys are short fingerprints.
app-package-file-other = This package file is not the package the workspace recorded.
app-package-file-publisher = This package file is signed by { $signed }, not { $publisher }.

# A share refused because a rule keeps the person it is for from what it would let them do: the
# item's path, and what to do instead.
files-share-kept-from-reading = This can't be shared: a rule keeps that person from reading “{ $path }”. Take the rule away first.
files-share-kept-from-changing = This can't be shared to edit: a rule keeps that person from changing “{ $path }”. Share it to view, or take the rule away first.
