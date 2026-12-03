# Notices the session shows the person: storage running out, the media codecs
# arriving, the session or the computer having stopped, an update waiting for a
# restart, and the machine's graphics having stopped.
battery-app-name = Power
battery-low-title = Battery low
battery-low-body = { $percent }% remaining. Consider plugging in.
battery-critical-title = Battery critically low
battery-critical-suspend-body = { $percent }% remaining. Suspending to protect your work.
battery-critical-plug-body = { $percent }% remaining. Please plug in now.

idle-inhibit-unnamed-app = An app

## What keeps this machine from suspending while someone uses it from another

## of their devices.
remote-use-hold = Remote use from another of your devices

## An agent on another of the person's devices that works here.
device-agents-not-accepted = This device doesn’t accept agents from your other devices. Turn on “Accept agents from my other devices” in its Settings, under Devices.
device-agent-stopped = You stopped this agent on that device.

storage-app-name = Storage
storage-volume-home = your files
storage-volume-system = the system
storage-low-title = Storage is almost full
storage-low-body = { $free } left for { $volume }. Delete large downloads or open Settings, Storage to free space.
storage-full-title = Storage is full
storage-full-body = Only { $free } left for { $volume }. New files and changes may not be saved until you free space. Everything else keeps working.

graphics-app-name = Graphics
graphics-stopped-title = Graphics stopped responding
graphics-stopped-body = Everything keeps working, but may be slower until you restart the computer.
files-mount-app-name = Files
app-folder-refused-app = Tilo
app-folder-refused-title = { $app } was restarted
app-folder-refused-body = It was restarted because the workspace no longer lets it use { $folder }.
files-mount-not-yours-title = These are { $name }'s files
files-mount-not-yours-body = On this computer, only { $name }'s account opens them. Sign in as { $name } to use them.
files-mount-unowned-title = Files on this computer are not open yet
files-mount-unowned-body = They open for the person they belong to once that person signs in here.
files-mount-yours-title = Your files on this computer are not open yet
files-mount-yours-body = They open once this computer's files service starts again for you. Restarting the computer starts it.

codec-app-name = Video and audio formats
codec-hardware-ready = Hardware H.264/HEVC is ready
codec-installed = More video and audio formats are on
codec-installed-mesa-waiting = { $applies } Hardware H.264/HEVC follows once a matching driver is published.
codec-failed = More video and audio formats could not be turned on
codec-failed-retry = Open Settings, Updates, to try again.
codec-failed-with-error = { $error } Open Settings, Updates, to try again.

crash-notice-app-name = Desktop
crash-notice-title = The desktop restarted
crash-notice-froze-body = It stopped responding at { $time }. A record of what happened stays on this computer.
crash-notice-crashed-body = It stopped unexpectedly at { $time }. A record of what happened stays on this computer.
crash-notice-stopped-title = The computer restarted
crash-notice-stopped-body = It stopped unexpectedly before this start. A record of what happened stays on this computer.

identity-backup-app-name = Tilo identity
identity-backup-reminder-title = Your identity isn’t backed up yet
identity-backup-reminder-body = It lives only on this computer. A backup brings it back if this computer is lost; Devices offers it any time.
identity-backup-reminder-now = Back up
identity-backup-reminder-off = Don’t remind me
identity-backup-failed-title = The backup didn’t open

system-update-app-name = Updates
system-update-restart-title = Restart to finish updating
system-update-restart-body = Your windows come back after the restart.
power-restart = Restart

## What this machine could not read of its own update, so it did not act on

## it. The next look reads it again.
update-state-unreadable-title = The update state could not be read
update-state-unreadable-body = This computer could not read how far its last update got, so it did not act on it. It tries again by itself; Settings, Updates shows what it knows.

## A deployment this computer tried did not start within its tries and the

## boot loader went back to the version that worked before: said once, with

## where the failed tries left what they found.
system-update-went-back-title = Went back to the version before
system-update-went-back-body = { $what } did not start after { $tries } tries, so this computer went back to { $running }. What the failed tries left behind: { $summary }.
system-update-went-back-unnamed = The new version
system-update-went-back-several-tries = several
system-update-went-back-runs-before = the version before

## The staged update could not be applied while the computer ran and was

## taken back: said once per update, with the restart that completes it.
system-update-live-failed-title = The update needs a restart
system-update-live-failed-body = It could not finish while the computer was running, so nothing changed yet. Restart the computer to complete it.

## The list of the person's own workspaces that this computer kept could not

## be read: it starts the list again instead of showing nothing.
workspaces-app-name = Workspaces
workspace-not-founded-title = { $name } could not be saved to this computer's workspace service
workspace-not-founded-body = The workspace is only on this computer for now, and this session will try again. { $reason }

## The shell this device saved could not be opened: the person's own shell is

## still on disk and this session starts empty, so it is never written over.

## The shell from the version before this one, which was not brought over: it

## is still on disk, untouched, and this session has its own shell instead.

## A window this device left open whose app did not come back.
shell-window-not-installed = { $app } is not installed on this machine
shell-window-installed-nowhere = It is not installed on this machine
shell-window-would-not-start = { $app } could not be started
shell-window-did-not-open = { $app } started but did not open a window
shell-window-waits-for-host = { $app } is waiting for { $host } to take this device in
shell-window-not-allowed = This workspace does not let { $app } open here

## A window the person's record kept whose saved state this version cannot

## read: its tab says why the window is not here instead of the place being

## dropped.


send-to-agent-unnamed = Agent
send-to-resource = Send to
send-to-refused-title = Not sent to { $to }

## The registry of the programs the person downloaded does not read back: none

## of their apps is listed until it does, and none is gone.
refused-write-app = Changes
refused-write-title = { $device } didn’t take your change
refused-write-action-title = { $device } didn’t take “{ $action }”
refused-write-part-title = { $device } didn’t take { $refused } of the { $of } changes in “{ $action }”
refused-write-body = Your change stays on the devices that took it: { $reason }.
refused-write-not-your-step = You can only undo your own changes here.

## A setting the person changed was not left where this computer's own programs
## read it: it is kept, and they may still act on what was set before.
settings-app-name = Settings
settings-not-shared-title = Some programs missed a settings change
settings-not-shared-body = Some programs on this device may still use the previous setting.
settings-not-changed-title = Settings not changed
settings-unanswered-title = Settings change unconfirmed
settings-unanswered-body = This device didn't respond. Check { $sections } before trying again.
settings-refused-body = Your workspace didn't accept the change to { $sections }.

## This session is not taking part in the workspace's collaboration: what the
## person does here reaches no other device, and nothing anyone else does
## reaches here. Why is the reason the session was given.
collab-app-name = Tilo
collab-unavailable-title = Collaboration unavailable
collab-unavailable-body = What you do here stays on this computer: it does not reach your other devices or the people you work with, and nothing they do reaches you. { $reason }

## Why a device or a workspace did not take a change, as the rest of the

## sentence before it.
refusal-reason-revoked = the device's access was revoked
refusal-reason-expired = the device's certificate expired
refusal-reason-not-certified = the receiving device hasn’t verified the writer’s certificate yet
refusal-reason-forbidden = it may not change this
refusal-reason-malformed = the change could not be read
refusal-reason-waiting = it waits for earlier changes
refusal-reason-conflict = another change holds its place
refusal-reason-full = there is no room left there
refusal-reason-other = the reason is not known
refusal-reason-unsigned = it changes who is in the workspace, and an older version of Tilo made it or it was changed on the way
refusal-reason-not-your-step = only the member who made it may undo it

# What a person changed on a workspace's shared shell did not arrive there: the
# change stays on this device.
shell-not-shared-app = Shared shell
shell-not-shared-title = { $workspace } did not take your window layout
# The same of a workspace nobody named, and of one this device left before the notice came: there
# is no name to say.
shell-not-shared-title-unnamed = A workspace with no name did not take your window layout
shell-not-shared-title-gone = A workspace this device is no longer in did not take your window layout
shell-not-shared-body = It stays on this device: { $reason }.

# A member's device speaks another Tilo protocol version: the two work
# together again once one of them updates.

# What a person chose in search, on a card or on a notification did not
# happen, and the row they chose it on is gone: the notice says what they
# asked for and why it did not happen.
action-failed-app = Tilo
action-failed-title = { $what } did not work
action-failed-body = { $reason }
action-failed-that-row = Opening that search result
action-failed-that-notification = That notification's action
action-failed-that-app = Opening that app
action-failed-no-workspace = There is no workspace open.
action-failed-that-settings = Opening Settings
action-failed-that-files = Showing that file in Files
action-failed-that-change = Opening that change
action-failed-that-agent = Taking that agent's access back
downloaded-apps-app-name = Downloaded apps
downloaded-apps-unreadable-title = Your downloaded apps could not be read
downloaded-apps-unreadable-body = This computer could not read the list of programs you added to your apps, so they are not listed now. Nothing was removed: they are still on this computer.

## A display tool tried to put back a layout the person had just reverted.
display-tool-reapply-refused = { $tool } tried to reapply a display layout you reverted
display-tool-reapply-refused-unknown = A display tool tried to reapply a display layout you reverted

## The session's own resources: the input devices, the screen, the night light,

## the magnifier, the displays, the clipboard and the questions about the

## person's apps.
session-input = Input devices
session-toggle-touchpad = Turn the touchpad on or off
session-param-touchpad-on = Whether the touchpad is on; leave out to switch it
session-next-input-source = Type in the next keyboard input source
session-screen = Screen
session-lock = Lock the screen
session-log-out = Log out
session-power-menu = Show the power menu
session-night-light = Night light
session-night-light-toggle = Turn the night light on or off
session-param-night-light-on = Whether the night light is on; leave out to switch it
session-magnifier = Magnifier
session-magnifier-toggle = Turn the magnifier on or off
session-magnifier-zoom-in = Magnify more
session-magnifier-zoom-out = Magnify less
session-displays = Displays
session-input-devices = Input devices
session-privacy = Privacy
session-workspace-access = Workspace access
session-access-revoke = Take back access
session-access-set-outside = Let an app reach outside, or stop it
session-access-set-drive = Let an app drive one of your devices, or stop it
session-access-set-role = Give a member another role
session-access-remove-member = Remove a member
session-access-next-default = Have the next app open this kind here
session-access-next-personal-default = Have the next app open this kind for you
session-access-define-role = Create or rename a role
session-access-set-custom-role = Give a member a role of the workspace's own
session-access-remove-custom-role = Remove a role of the workspace's own
session-access-set-document-access = Set who may read a document
session-access-set-agent-answer = Answer what an agent may do in an app
session-access-reset-agent-answers = Return an agent's answers to its admission
session-access-set-agent-device = Let an agent use a device, or keep it off
session-access-reset-agent-exception = Ask again before an action it was always allowed
session-access-grant = Give someone a permission beyond their role
session-access-grant-drives = Let an app drive one of your devices
session-access-transfer-ownership = Hand the workspace to another member
session-access-review-activity = Review what was done in the workspace
session-access-add-emoji = Add a picture to the workspace's emoji
session-access-remove-emoji = Remove one of the workspace's emoji
session-workspace-access-no-workspace = No workspace is open here
session-access-you = You
session-access-allows-read = Read it
session-access-allows-write = Read and change it
session-access-allows-folder = Read the folder
session-access-allows-folder-write = Read and change the folder
session-access-no-records = This device keeps no record of chosen files
session-access-already-gone = That access is already gone
session-keyboard = Keyboard
session-spares = Spare processes
wireless-unavailable = Wireless displays aren't available right now
wireless-unavailable-detail = Try again in a moment.
wireless-search-failed = Couldn't look for wireless displays
wireless-search-failed-detail = Check that Wi-Fi is on, then try again.
wireless-connect-failed = Couldn't connect
wireless-connect-failed-detail = Check that the display is on and nearby, then try again.
wireless-lost = The display disconnected
wireless-lost-detail = Connect again when it's back.
wireless-stop-failed = Couldn't stop sharing
wireless-stop-failed-detail = Try again.
session-displays-next = Next display mode
session-displays-set = Arrange the displays
session-displays-open-sheet = Choose where the desktop appears
session-displays-close-sheet = Put the display sheet away
session-display-builtin = Built-in display
session-display-external = External display
session-clipboard = Clipboard
clipboard-not-kept-title = A copy was not kept
clipboard-not-kept-body = { $reason }
session-quick-settings = Quick Settings
session-shell-styles = Shell styles
session-style-make = Make it mine
session-style-check = Check a style package
session-style-install = Install a style package
session-turn-conversation = Whole conversation
session-devices = Devices
session-media-ask-title = Continue { $media } here?
session-media-ask-body = { $app } stopped on { $device } at this point.
session-media-ask-continue = Continue here
session-media-ask-decline = No, leave it
session-media-no-app-title = No app here can play it
session-media-no-app-body = { $media } from { $device } needs an app this device does not have.
session-media-failed-title = { $media } did not continue here
session-media-failed-body = { $app } did not take it: { $error }
session-media-gone = That hand-off is over.
session-media-no-player = Nothing here plays media.
session-wifi-shared-title = Password for { $network } shared with { $devices }
session-wifi-shared-body = They join it without typing the password.
session-wifi-refused-title = Password could not be shared with { $devices }: { $error }
session-wifi-refused-body = Your devices will ask for it when they join.
session-wifi-your-devices = your other devices
session-device-and = { $first } and { $second }
session-continuity = Continue from another device
session-continuity-page-unavailable = The page is no longer available. Open it on your other device and try again.
session-continuity-page-unreachable = Your other device did not answer. Make sure it is online and try again.
session-speakers = Speakers
session-devices-press = Press one of your devices
session-devices-another = another of your devices
session-tether-app = Connection sharing
session-tether-asked = Asking { $device } for its connection
session-tether-asked-body = Its owner says yes on it, and this device joins its hotspot.
session-tether-joined = Using { $device }'s connection
session-tether-joined-body = Stop it in Devices whenever you like; it stops on its own within the hour.
session-tether-sharing = Sharing this connection with { $device }
session-tether-sharing-body = Its hotspot stops when { $device } is done, or within the hour.
session-tether-not-shared = No connection shared
session-tether-declined = { $device } said no.
session-tether-not-started = { $device } could not start its hotspot.
session-tether-not-joined = This device could not join the hotspot of { $device }.
session-tether-given-up = { $device } did not answer in time, or left.
session-tether-ended = Connection sharing stopped
session-tether-ended-body = { $device } and this device no longer share a connection.
session-tether-unknown = That device is not one of yours.
session-tether-same = A device cannot use its own connection.
session-tether-already = This device uses another device's connection already.
session-tether-ask-title = Share this device's connection with { $device }?
session-tether-ask-body = This device starts a hotspot only your devices know the password of, for an hour at most.
session-tether-ask-share = Share
session-tether-ask-decline = Don't share
session-remote-app = Your devices
session-remote-camera = camera
session-remote-microphone = microphone
session-remote-scanner = scanner
session-remote-controller = game controller
session-remote-asked = Asking { $device } for its { $what }
session-remote-asked-body = Its owner says yes on it.
session-remote-using = Using { $device }'s { $what } in { $app }
session-remote-using-body = It stops when { $app } leaves the front, or when you stop it in Devices.
session-remote-lent = { $device } is using this device's { $what }
session-remote-lent-body = Stop it in Devices whenever you like.
session-remote-not-shared = Nothing shared
session-remote-declined = { $device } said no.
session-remote-given-up = { $device } did not answer in time, or left.
session-remote-failed = { $device } and this device could not start it: { $why }
session-remote-ended = Sharing stopped
session-remote-ended-body = { $device } and this device no longer share the { $what }.
session-remote-no-front = Open the app to use it in first.
session-remote-no-controller = No game controller is plugged in here.
session-remote-realtime-off = Realtime sessions are off in Settings, Continuity.
session-remote-controllers-off = Game controllers are off in Settings, Continuity.
session-remote-ask-title = Let { $device } use this device's { $what } for { $app }?
session-remote-ask-body = For five minutes at a time, while { $app } stays in front there.
session-remote-ask-controller-title = Let { $device }'s game controller play { $app } here?
session-remote-ask-controller-body = It reaches only { $app }, for five minutes, and stops when another app comes to the front.
session-remote-ask-allow = Allow
session-remote-ask-decline = Don't allow
session-bluetooth-app = Bluetooth
session-bluetooth-moved = { $accessory } moved
session-bluetooth-moved-body = It works on { $device } now.
session-bluetooth-moving = Moving { $accessory }
session-bluetooth-moving-body = It will work on { $device }.
session-bluetooth-no-identity = This computer is not one of your devices.
session-bluetooth-not-connected = It is not connected here.
session-bluetooth-not-connected-there = It could not connect on { $device }.
session-bluetooth-not-paired-there = { $device } does not have it paired.
session-bluetooth-not-released = This device could not let go of it.
session-bluetooth-moving-already = It is moving already.
session-bluetooth-stayed = { $accessory } stayed here
session-bluetooth-taken = { $accessory } is here now
session-bluetooth-taken-body = { $device } moved it.
session-bluetooth-target-away = The other device is not online.
session-bluetooth-target-unknown = The other device is not one of yours.
session-bluetooth-timed-out = The move took too long.
session-bluetooth-unknown = That is not a Bluetooth address.
session-notifications = Notification centre
session-time = Time
session-clock = Clock

session-nearby-send = Nearby Send
session-windows = Windows
session-windows-new-strip = Move to a new strip
session-windows-delete-strip = Delete the strip
session-tray = Tray
session-invite = Invite
session-agents = Agents
session-styles = Styles
session-wallpaper = Wallpaper
wallpaper-not-a-picture = That file is not a picture
session-live = Live now
session-folders = Folders
session-browse-label = File question
session-browse-unreadable = That folder can't be opened.
session-browse-outside = This question shows only its own folder.
session-browse-over = This question is over
session-search = Search
session-launchpad = Welcome
session-notice = Notice
session-notice-press = Press the notice's button
session-notice-hide = Dismiss the notice
session-notifications-dismiss = Dismiss the notification
session-notifications-act = Run the notification's action
session-notifications-clear = Clear the notification centre
session-notifications-undo-clear = Bring back the cleared notifications
session-notifications-reply = Reply in the notification
session-notifications-open = Open the notification
session-notifications-hand-to-agent = Hand the notification to your agent

## A notification another of the person's devices projected here: the app it

## came from and the device that showed it first.
notification-from-device = { $app } from { $device }
notification-from-device-only = From { $device }

## A notification a program sent from a terminal, with no app this device

## knows behind it: the person reads where it came from, never a bare

## command name.
notification-sender-terminal = Terminal

## The person asked to report a problem and this computer has nowhere to

## send one: the report box says so where they asked, rather than opening

## on an address that would never carry it.
session-feedback-nowhere = Report a problem
session-feedback-nowhere-body = This computer is not set up to send reports about Tilo.
# The files a report carries by default, as the chips on its box and the files in Chat name them.
session-report-recording = Recording
session-report-picture = Screenshot
session-apps = Apps
session-apps-uninstall = Uninstall an app
session-apps-uninstall-no-workspace = This app runs in no workspace you may change.
session-param-app = The app's name

## A timer Clocks ran in the background has come due.
clock-due-title = Clocks
clock-due-body = Time is up

## A drive was plugged in and is ready to open or eject.
drives-app-name = Drives
drives-medium-title = { $name } ({ $size })
drives-unnamed = Removable drive
drives-body = Plugged in. Open it to see what is on it, or eject it before you pull it out.
drives-open = Open
drives-eject = Eject

## What came of uninstalling an app, or taking it off the person's apps.
app-list-app-name = Apps
app-list-gone-title = App not found
app-list-gone-body = It's no longer in your apps.

app-list-uninstalled = Uninstalled { $name }
app-list-uninstalled-file = Its file is in the Trash.
app-list-uninstalled-files = All its copies are in the Trash.
app-list-removed = Removed { $name } from your apps
app-list-add-failed = Couldn't add { $name } to your apps
app-list-locate-failed = Couldn't find { $name }
app-list-remove-failed = Couldn't remove { $name } from your apps
app-list-uninstall-failed = Couldn't uninstall { $name }

## What came of asking a sleeping device to wake up.
device-wake-app-name = Devices
device-wake-rejoined = { $device } is awake
device-wake-not-rejoined = { $device } did not wake up
device-wake-not-rejoined-body = It got a wake-up signal but has not come back. It may be off or out of power.
device-wake-failed = { $device } could not be woken
device-wake-failed-body = No wake-up signal could be sent on its network.

## What a screen reader says about a pointer: whose it is, and the

## window they are over.

## What the status cluster says of the machine in a line, for a reader

## that hears it rather than sees its glyphs.
status-battery = Battery { $percent }%
status-battery-charging = Battery { $percent }%, charging
status-muted = Muted
status-offline = Offline
status-volume = Volume { $percent }%
status-wifi = Wi-Fi
status-wifi-named = Wi-Fi: { $name }
status-wired = Wired
status-wired-named = Wired: { $name }

## The shell waits while this device's certificate is outside its validity at

## the clock's reading: the identity on disk is intact, and the screen says

## what the clock must reach before the shell opens by itself.
identity-clock-wait-title = Waiting for the clock
identity-clock-wait-body = Your Tilo identity is safe. The desktop opens once this computer's date and time are right.
identity-clock-wait-not-yet-valid = Your Tilo identity is safe. Its certificate starts at { $valid }, and this computer's clock reads { $now }. The desktop opens by itself once the clock passes that, or you set the date and time.
identity-clock-wait-expired = Your Tilo identity is safe. Its certificate ran until { $until }, and this computer's clock reads { $now }. The desktop opens by itself once the date and time are set right.
session-not-started-title = Tilo didn't start
session-not-started-body = Nothing you do here would be kept. Log out, then log in again. If Tilo still doesn't start, restart and choose Tilo Repair Mode from the boot menu.

## The shell waits for this computer's Tilo to answer who this account is to it,
## which a start that waits out the network answers after a while: the person
## is taken up, and the desktop opens, as soon as it does.
session-starting-title = Tilo is starting…
session-starting-body = The desktop opens by itself as soon as this computer's Tilo answers.

## what the readout calls the keyboard, whose backlight it just changed.
osd-keyboard-name = Keyboard

## What a paste of copied files into a folder did.
paste-app-name = Files
paste-refused-title = Nothing was pasted
paste-nothing-to-paste = Every name was taken, or the files are already in that folder.
paste-not-a-folder = { $path } is not a folder.
paste-stopped = { $reason }
paste-failed-title = Some files were not pasted
paste-failed-body = { $failed } of { $total } were not pasted. { $name }: { $reason }
paste-undone-title = The last paste did not finish
paste-undone-body = { $landed } of { $total } were already pasted. Those are kept; the rest is where it was.
paste-undone-trouble = { $landed } of { $total } were already pasted. Those are kept; the rest could not be put back yet: { $reason }

## What the shell's own rows say: the question on the person's avatar, a running

## application's tray item, and what the roster is called to assistive technology.
session-answer-ask = Answer
session-ask-later = Ask me later
session-tray-open = Open
session-live-press = Press
session-live-close = End
session-live-collapse = Keep off the bar
session-live-expand = Show as a card
session-live-fold = Back to the bar
session-live-seek = Go to
session-live-move = Move the card
session-agents-stop = Stop
session-people = People

## Who is here: the roster's own actions, which the bar's faces and a person's

## card call as they call any app's.
people-show = Open who is here
people-close = Close who is here
people-show-person = Show a person
people-show-person-person = The person, as the list names them
people-follow = Follow
people-follow-person = The person, as the list names them
people-unfollow = Stop following
people-wave = Wave
people-wave-person = The person, as the list names them
people-message = Message
people-message-person = The person, as the list names them
people-go-to = Go where they are working
people-go-to-person = The person, as the list names them
people-join-call = Join the call
people-join-call-person = The person, as the list names them
people-join-call-channel = The call to join
people-name = Your name
people-name-name = The name everyone here sees
people-doing = What you are doing
people-doing-text = What you are doing, in your own words
people-availability = How available you are
people-availability-availability = How available you are: available, focused, away or inactive
people-pair-device = Add a device
people-settings = Open your settings
people-settings-link = The settings page as `settings://devices_access`; yours when empty

## What the lock screen is called while it is up.
session-lock-screen = Lock screen

## What a window moved to another workspace asks, what it says when the app did

## not start where the person put it, and what it says when the record the window

## shows could not go along.
window-move-app-name = Workspaces
window-move-ask-title = Move { $app } to { $workspace }?
window-move-ask-copy-title = Copy { $app } to { $workspace }?
window-move-ask-what = Move: the app starts again there, with the permissions that workspace gives it, and this window closes.
window-move-ask-carries = Move: what the window shows goes there, edits and all, and this window closes.
window-move-ask-copies = Copy: what the window shows stays here, and a copy opens there. From then on each has its own edits.
window-move-ask-fresh = Open fresh: the app opens there on nothing of this window's, and this window stays as it is.
window-move-ask-blocked = Another window in { $workspace } shows the same thing, so it can't move. Copy it, or close that window first.
window-move-ask-they-see = Everyone in { $workspace } will see what goes there.
window-move-ask-they-lose = If it moves, everyone else in { $workspace } loses access to it.
window-move-ask-you-leave = If it moves, it stops running in { $workspace }, and what that workspace keeps stays there.
window-move-ask-carry = Move
window-move-ask-copy = Copy
window-move-ask-open-fresh = Open fresh
window-move-ask-stay = Leave it
window-move-stayed-title = { $app } did not move to { $place }
window-move-stayed-body = The window stayed in { $workspace }: { $reason }.
window-move-unopened-title = { $app } did not open in { $place }
window-move-unopened-body = The window in { $workspace } is as it was: { $reason }.
window-move-reason-record = its record cannot be moved to that workspace
window-move-reason-protected = this window keeps its contents on this device
window-move-reason-page = use “Open here” on your other device to open an available page independently
window-move-reason-unsaved = the app did not save what it shows
window-move-reason-storage = this computer could not keep it there
window-move-reason-no-window = the app opened no window there
window-move-reason-no-start = the app did not start there
window-move-reason-offline = { $device } is offline
window-move-reason-no-answer = { $device } did not open it
window-move-reason-not-installed = { $app } isn't installed on { $device }
window-move-offer-title = You can't add { $app } to { $workspace }
window-move-offer-reader = You can only read { $workspace }, so { $owner } decides whether it goes there.
window-move-offer-moves = If they accept, what the window shows moves there and leaves { $workspace }.
window-move-offer-copies = If they accept, a copy of what the window shows goes there, and this one stays in { $workspace }.
window-move-offer-withdraw = You can withdraw the request until they answer.
window-move-offer-ask = Ask { $owner } to accept
window-move-offer-the-owner = the owner
window-move-offered-title = Asked { $owner } to accept { $title }
window-move-offered-body = It goes to { $workspace } once they accept. The window stays as it is meanwhile.
window-move-offered-withdraw = Withdraw
record-offer-app = Workspaces
record-offer-someone = Someone
record-offer-ask-title = Accept { $title } from { $who }?
record-offer-ask-move = { $who } can only read { $workspace }. If you accept, it moves here from { $from }, as your change, which you can undo.
record-offer-ask-copy = { $who } can only read { $workspace }. If you accept, a copy comes here from { $from }, as your change, which you can undo.
record-offer-ask-accept = Accept
record-offer-ask-decline = Decline
record-offer-taken-title = { $title } is here now
record-offer-taken-body = It's in { $workspace }, as your change.
record-offer-untaken-title = { $title } wasn't added
record-offer-reason-refused = This workspace didn't accept it.
record-offer-reason-storage = This computer couldn't keep it.
record-offer-accepted-title = { $who } accepted { $title }
record-offer-accepted-move = It moved to { $workspace }.
record-offer-accepted-copy = A copy is in { $workspace } now.
record-offer-declined-title = { $who } declined { $title }
record-offer-declined-body = It stays in { $workspace }.

## The person's own card in the top bar: what it offers about who they are.
profile-action-pair-device = Add a device
profile-action-settings = Settings
profile-action-devices-access = Devices and access
profile-name-not-saved = Your name was not saved
profile-picture-not-found = That picture is no longer where you chose it
profile-picture-not-saved = Your picture was not saved

## A capture, while the capture studio's bar is down: the card the floating

## layer and the bar's pill show, and what its controls do.
capture-recording-title = Screen recording
capture-recording-stop = Stop
capture-recording-pause = Pause
capture-recording-resume = Resume
capture-replay-title = Replay buffer
capture-replay-save = Save
capture-replay-stop = Stop
capture-shot-title = Screenshot
capture-shot-copy = Copy
capture-shot-mark = Mark up
capture-shot-open = Open
capture-shot-reveal = Show in folder
capture-shot-dismiss = Done
capture-failed-not-saved = Couldn't save the screenshot
capture-failed-not-saved-permission = Tilo can't write to { $folder }
capture-failed-not-saved-no-room = there's no room left in { $folder }
capture-failed-not-saved-read-only = { $folder } is read-only
capture-failed-not-saved-folder = there's no folder at { $folder }
capture-failed-not-saved-other = the system wouldn't let Tilo write to { $folder }
capture-failed-copy-instead = Copy instead
capture-failed-dismiss = Done
capture-target-display = The whole desktop
capture-target-window = A window
capture-target-region = An area of the desktop

# The agent the session makes in a workspace that keeps none, when a person
# asks from the canvas (shell.md §8.1).
session-agent-name = Assistant

style-failed-app-name = Shell
style-failed-title = Your style could not be shown
style-failed-body = { $style } could not be shown, so the shell shows Strips. Your choice is kept.

press-refused-app-name = Shell
press-refused-title = That action did not run
press-refused-body = { $reason }

## Someone mentioned the person in a record of the workspace.
mention-notice-title = { $name } mentioned you in ‘{ $place }’
mention-notice = { $name } mentioned you
mention-notice-someone = Someone
mention-notice-open = Open

## What a call says it wants a device for, when the call asks the person

## to allow its camera, microphone or screen.
call-microphone-reason = to be heard in the call
call-camera-reason = to be seen in the call
call-camera-test-picture = Test picture
call-screen-reason = to share this screen in the call
call-card-mute = Mute
call-card-unmute = Unmute
call-card-deafen = Deafen
call-card-undeafen = Undeafen
call-card-leave = Leave
call-card-open = Open
call-card-joining = Joining
call-card-reconnecting = Reconnecting
call-card-muted = Muted
call-card-deafened = Deafened
call-card-connected = Connected
call-card-continue = Continue on { $device }
call-card-moving = Moving to { $device }
call-move-app = Calls
call-move-ask-title = Take the call from { $device }?
call-move-ask-body = You stay in the { $app } call: it comes over as it is, with your microphone and camera as they were, and leaves { $device } once it's live here.
call-move-ask-take = Take call
call-move-ask-decline = Not now
call-move-stayed-title = The call stayed on this device
call-move-reason-declined = It wasn't taken on { $device }.
call-move-reason-no-answer = { $device } didn't answer in time.
call-move-reason-late = It was taken on { $device } too late.
call-move-reason-not-live = The call couldn't start on { $device }.
call-move-not-taken-title = The call couldn't start here
call-move-not-taken-body = You're still in it on { $device }.

## What the window names
session-resource-keyboard = On-screen keyboard
session-resource-diagnostics = Session diagnostics
session-diagnostics-profile-start = Profile the session's frames
session-diagnostics-profile-stop = Stop profiling the session
session-diagnostics-profile-status = What the session's profiler and heap are doing
session-resource-window-menu = Window menu

## The power menu's rows, as the palette, a script and an agent read them.
session-power-lock = Lock the screen
session-power-log-out = Log out
session-power-switch-user = Switch user
session-power-suspend = Suspend
session-power-restart = Restart
session-power-shut-down = Shut down
session-resource-surfaces = Surfaces
session-resource-power-menu = Power menu
session-resource-display-confirm = Display change
session-resource-power-hold = Log out?
session-resource-shortcut-guide = Keyboard shortcuts
session-resource-keyboard-focus = Keyboard focus
session-resource-layout = Layout
session-resource-layout-history = Layout history
session-strip-width = Strip, { $width }% wide
session-place = Place

## What the layout's actions say, where the palette, a script and an agent read them.

session-action-undo = Undo the last layout change
session-action-redo = Redo the last layout change
session-action-clear-recents = Clear the person's recents
session-action-clear-recents-app = The app whose recents to clear, by its id
session-action-clear-recents-kind = The type whose recents to clear, as its app publishes it
session-action-pin = Pin a place, so an agent's changes leave it alone
session-action-pin-pinned = Whether it is pinned
session-action-position = Stand a place at a point on the canvas, as a drag that let it go there
session-action-position-x = Its canvas x
session-action-position-y = Its canvas y
session-action-size = Give a place a size, as dragging its edge does
session-action-size-width = Its width in canvas pixels
session-action-size-height = Its height in canvas pixels
session-action-drawn = Report how tall a hugging place is drawn now, as its canvas sees it
session-action-drawn-height = Its drawn height in canvas pixels
session-action-close = Close a place
session-action-activate = Bring a place in front of its strip
session-action-move = Move a place into a row, or into a strip as a tab of it
session-action-move-row = The row it goes into
session-action-move-strip = The strip it becomes a tab of, in that strip's row
session-action-move-before = The place it goes before in that strip
session-action-float = Float a place above its workspace's windows, where every member sees it
session-action-float-corner = The corner of the work area it keeps its distance from: top-left, top-right, bottom-right (the default) or bottom-left
session-action-float-dx = Its distance from that corner's side edge, in canvas pixels
session-action-float-dy = Its distance from that corner's top or bottom edge, in canvas pixels
session-action-float-width = Its width in canvas pixels
session-action-float-height = Its height in canvas pixels
session-action-snap-back = Snap a floating place back among its workspace's windows
session-action-snap-back-row = The row it goes into; its own when left out
session-action-snap-back-before = The place it goes before in that row
session-action-resize = Resize a strip
session-action-resize-permille = Its width in per-mille of the row
session-action-maximize-strip = Maximize a strip, so it stands alone and fills the shell
session-action-maximize-strip-on = Whether it fills the shell
session-action-show = Show another resource in a place, keeping the place where it is
session-action-show-place = The place, by its resource
session-action-show-resource = The resource it shows from now on
session-action-show-view = The view it shows it through
session-action-retry-query = Look for what a place's search names again
session-action-retry-query-place = The place, by its resource
session-action-place = Put a resource on the canvas as one of its views
session-action-place-workspace = The workspace whose canvas it stands on, by its id; the one in front when left out
session-action-place-row = The row it stands in; the row in front when left out
session-action-place-strip = The strip it stands in; a new one when left out
session-action-place-place = The id the new place takes; a new one when left out
session-action-place-resource = The resource it shows
session-action-place-view = The view it shows it through
session-action-place-x = Its canvas x
session-action-place-y = Its canvas y
session-action-place-width = Its width in canvas pixels
session-action-place-height = Its height in canvas pixels
session-action-place-float = Floats it above its workspace's windows at this corner of the work area: top-left, top-right, bottom-right (the default) or bottom-left
session-action-place-dx = A float's distance from that corner's side edge, in canvas pixels
session-action-place-dy = A float's distance from that corner's top or bottom edge, in canvas pixels
session-action-place-found = Put what a text finds on the canvas, or into a strip as a tab
session-action-place-found-text = What to find and place
session-action-place-found-view = The view it shows it through
session-action-place-found-strip = The strip it joins as a tab, by its id; a strip of its own when left out
session-action-place-found-x = Its canvas x
session-action-place-found-y = Its canvas y
session-action-open = Open a resource with its own view, beside what the ask is in
session-action-open-resource = The resource it shows
session-action-open-view = The view it shows it through
session-action-open-beside = The resource whose place it stands beside, by its address; the place in front when left out
session-action-show-match = Show a match of the search in this place
session-action-show-match-resource = The resource the row names
session-action-retry = Look for it again
session-action-remove-row = Remove an empty strip from its workspace
session-action-remove-row-row = The strip, by its resource

## Actions

so-tilo-session-switch-workspace = Switch to workspace
so-tilo-session-invite-invitations = List invitations
so-tilo-session-invite-issue-invitation = Make an invitation link
so-tilo-session-invite-show-invite = Invite people
so-tilo-session-invite-show-connect = Connect an agent or computer
so-tilo-session-invite-show-pair-device = Add a device
so-tilo-session-invite-open-link = Open a link
so-tilo-session-invite-cancel-invitation = Cancel invitation
so-tilo-desktop-overlays-show-surface = Show or hide a panel
so-tilo-desktop-overlays-walk-switcher = Switch windows
so-tilo-desktop-overlays-select-switcher = Choose window in switcher
so-tilo-desktop-overlays-commit-switcher = Go to chosen window
so-tilo-desktop-overlays-pick-emoji = Write the picked emoji into the field the person types in, and close the picker.
so-tilo-desktop-overlays-close-emoji = Close the emoji picker without writing anything

## Actions

so-tilo-session-clipboard-clear = Clear the history
so-tilo-session-clipboard-copy = Copy text
so-tilo-session-clipboard-paste = Paste a copy
so-tilo-session-clipboard-paste-files = Paste files
so-tilo-session-clipboard-pin = Pin the copy
so-tilo-session-clipboard-remove = Remove a copy from the history
so-tilo-session-devices-found = Start a new person on this device
so-tilo-session-continuity-take = Continue the app another device has in front
so-tilo-session-continuity-dismiss = Put the offer to continue away
so-tilo-session-devices-hand-off = Hand off an accessory
so-tilo-session-devices-log-in = Log in with a ticket
so-tilo-session-devices-press = Press one of the person's devices
so-tilo-session-displays-brightness-down = Dimmer
so-tilo-session-displays-brightness-up = Brighter
so-tilo-session-displays-close-sheet = Close the display sheet
so-tilo-session-displays-next-mode = Next display mode
so-tilo-session-displays-open-sheet = Open the display sheet
so-tilo-session-displays-set-brightness = Set the brightness
so-tilo-session-displays-set-display-brightness = Set one display's brightness
so-tilo-session-displays-set-mode = Use this mode
so-tilo-session-keyboard-invoke-action = Run one of the actions the field in front offers beside typing
so-tilo-session-keyboard-keep = Keep a word as typed
so-tilo-session-keyboard-learn = Learn a word after another
so-tilo-session-keyboard-paste = Paste
so-tilo-session-keyboard-preedit = Show the composing text
so-tilo-session-keyboard-press-key = Press a key
so-tilo-session-keyboard-set-layouts = Set the letter layouts
so-tilo-session-keyboard-set-visible = Show the keyboard
so-tilo-session-keyboard-teach = Learn where taps land on a letter
so-tilo-session-keyboard-type-text = Type text
so-tilo-session-notifications-act = Choose an action
so-tilo-session-notifications-clear = Clear all
so-tilo-session-notifications-dismiss = Dismiss
so-tilo-session-notifications-notify = Post a notification
so-tilo-session-notifications-hand-to-agent = Hand to agent
so-tilo-session-notifications-open-notice = Open
so-tilo-session-notifications-set-quiet = Hold banners back
so-tilo-session-notifications-undo-clear = Bring back the cleared notifications
so-tilo-session-quick-settings-hide-control = Remove a control
so-tilo-session-quick-settings-move-control = Move a control
so-tilo-session-quick-settings-reset-controls = Reset the panel
so-tilo-session-quick-settings-show-control = Add a control
so-tilo-session-send-to-send = Send to
so-tilo-desktop-overlays-close-surface = Close a surface
so-tilo-desktop-overlays-open-surface = Open a surface
so-tilo-desktop-window-menu-choose = Choose a row
so-tilo-desktop-window-menu-close = Close the window menu
so-tilo-desktop-window-menu-open = Open the window menu

## A declared action's parameter description is read as `<label>-<argument>`.

session-toggle-touchpad-on = Whether the touchpad is on; leave out to switch it
session-night-light-toggle-on = Whether the night light is on; leave out to switch it
session-apps-uninstall-app = The app's name

## Handing a file to a receiver that is not one of your own devices.

airdrop-verify-title = Verify AirDrop receiver
airdrop-verify-detail = File: { $name }
    Size: { $bytes } bytes
    Receiver: { $endpoint }
    Enter the receiver's SHA-256 certificate fingerprint as 64 hexadecimal digits from its trusted console or another independently verified channel. This sends the staged file once, only if the fingerprint matches. Cancel if you cannot verify the receiver.
airdrop-verify-send-once = Send once
airdrop-verify-fingerprint = Receiver fingerprint
program-asks-gone = The program that asked has closed; ask again from it
airdrop-verify-cancel = Cancel
airdrop-error-verification = Fingerprint differs. Check the receiver; nothing sent.

so-tilo-session-notifications-reply = Reply in a banner that offers a reply
session-osd = Readout

## Banners

session-banners = Banners
so-tilo-session-banners-open-banner = Open the notification
so-tilo-session-banners-dismiss = Dismiss the notification
so-tilo-session-banners-act = Choose on the notification
so-tilo-session-banners-reply = Reply to the notification
so-tilo-session-banners-snooze = Snooze the notification
so-tilo-session-banners-focus-newest = Focus the newest notification
so-tilo-session-banners-read = Read it in full
so-tilo-session-banners-answer-call = Answer the call
so-tilo-session-banners-decline-call = Decline the call

## The Devices section's rows: what a device says of itself, and what a press on it does.
devices-row-offline = Offline
devices-row-online = Online
devices-row-nearby = Nearby
devices-row-play-here = Play { $media } here
devices-refused-send = What plays here did not reach { $device }. Press it again.
devices-refused-no-workspace = What plays here belongs to no workspace, so no device can take it.
devices-row-wake = Wake
devices-row-action-dismiss = Dismiss
devices-row-action-send = Send
devices-row-action-stop = Stop
devices-row-allow-audio = Allow this remote audio once
devices-row-audio-app = Audio of the focused app
devices-row-audio-choose = Choose a device below
devices-row-decline-audio = Decline this remote audio
devices-row-requested-allow-once = { $source } asked for this
devices-row-send-here = Takes this device's sound
so-tilo-desktop-confirm-approve = Run the action the question asks about
so-tilo-desktop-confirm-cancel = Run nothing, and put the question away
so-tilo-desktop-power-menu-open = Open the power menu
so-tilo-desktop-power-menu-close = Close the power menu

## The workspace's activity, served to an app as `so.tilo.activity`.

so-tilo-activity = Activity
session-this-computer = This computer

session-host-account = Hosting account

session-yours = Your Tilo

daemon-reconnecting = Reconnecting…
window-awaiting-readmission = This app lost its connection. Try again shortly. If it stays disconnected, close its windows and reopen it.
daemon-unreachable = The device's service is not running; reconnecting…
daemon-sign-in-again = Sign in again to reconnect this session

# Deleting a workspace: the question the desktop asks wherever deleting was
# asked for, drawn like every other question the person answers.
workspace-delete-title = Delete { $name }?
workspace-delete-body = Everything in this workspace goes with it: its windows, its groups, its history. It disappears from every device that has it.
workspace-delete-confirm = Delete
workspace-delete-keep = Keep

# Adding a program the person downloaded to their apps, and uninstalling an app.
add-app-title = Add { $name } to apps?
add-app-add = Add to apps
add-app-decline = Don't add
add-app-move = Move to Applications
add-app-move-detail = Keeps it in the Applications folder in your files
uninstall-title = Uninstall { $name }?
uninstall-action = Uninstall
uninstall-cancel = Cancel
uninstall-files = { $count ->
    [one] Its file goes to the Trash, where you can restore it.
   *[other] All { $count } copies go to the Trash, where you can restore them.
}
uninstall-home-folder = Home

## The tablet pad map: what each button, ring and strip of a pad does now.
session-pad-map = Pad map
pad-map-hint = Shown while the button is held
pad-map-button = Button { $number }
pad-map-ring = Ring { $number }
pad-map-strip = Strip { $number }
pad-map-entry = { $control }: { $action }
pad-map-mode-switch = Next mode (now { $mode } of { $modes })
pad-map-shows-map = Shows this map
pad-map-app-decides = Up to the app
pad-map-nothing = Does nothing
pad-map-dial-scroll = Scroll
pad-map-dial-zoom = Zoom
pad-map-dial-brush-size = Brush size
pad-map-dial-volume = Volume
pad-map-dial-brightness = Brightness

display-confirm-keep = Keep
display-confirm-revert = Revert
display-confirm-countdown = Reverting in { $seconds } s
display-confirm-applying = Applying…
display-confirm-answer-pending = Saving the display answer…
display-confirm-tool-title = Keep the display change from { $tool }?
display-confirm-title = Keep these display settings?
display-confirm-always = Keep, and don't ask again for { $tool }
display-confirm-a11y-description = A display tool changed a screen you're using, or picked a mode it hasn't shown before, which can leave it blank. Enter keeps the change; Escape, or waiting, restores the previous layout.
# Logging out or shutting down while an app holds work that is not saved: the
# question names the apps and lets the person go ahead or stay.
power-hold-log-out-title = Log out?
power-hold-log-out-body = { $apps }. Logging out closes them.
power-hold-shut-down-title = Shut down?
power-hold-shut-down-body = { $apps }. Shutting down closes them.
power-hold-log-out-anyway = Log out anyway
power-hold-shut-down-anyway = Shut down anyway
power-hold-cancel = Stay

guide-title = Keyboard shortcuts
guide-reopen-hint = Navigation shortcuts can be changed here
guide-done = Done
guide-press-new-shortcut = Press a new shortcut for “{ $action }”
guide-listening-cancel = Cancel
guide-rebind-needs-modifier = Add Super, Ctrl, Alt or Shift to printable keys.
guide-rebind-in-use = Already used for “{ $action }”. Press another shortcut.
guide-rebind-reserved = F1 and Print Screen are reserved by the desktop.
guide-rebind-unsupported = That shortcut is not supported. Press another shortcut.
guide-rebind-taken-by-action = Already used to run an action. Press another shortcut.
guide-rebind-save-failed = Could not save that shortcut. Press another shortcut.
guide-reset-in-use = A default is already used for “{ $action }”. Change that shortcut first.
guide-reset-taken-by-action = A default now runs an action. Change that shortcut first.
guide-reset-invalid = Could not restore the default shortcuts.
guide-reset-save-failed = Could not restore the defaults.
guide-navigation-heading = Edit navigation shortcuts
guide-essentials-heading = Desktop essentials
guide-group-windows = Windows and workspaces
guide-group-search = Search and system
guide-group-capture = Capture and display
guide-pointer = Pointer: click a window to focus it, drag tabs or groups to reorder them, drag an edge to resize
guide-controller-intro = Move with the stick or D-pad. Hold { $guide } to arrange windows. In a fullscreen game only { $guide } chords reach the desktop.
guide-row-move-focus = Move focus
guide-row-select = Select
guide-row-back = Back
guide-row-app-actions = Actions for this app
guide-row-search = Search
guide-row-tabs = Tabs
guide-row-workspaces = Workspaces
guide-overview = Overview
guide-row-this-guide = This guide
guide-row-windows = Windows
guide-row-strips = Strips
guide-row-move-window = Move window
guide-row-quick-settings = Quick settings
guide-reset = Reset to default
guide-row-move-tab = Move tab
guide-row-maximize = Maximize or restore
guide-row-move-group = Move group
guide-row-resize = Resize
guide-row-move-group-strip = Move group to strip
guide-unassigned = Unassigned
guide-unassigned-inline = unassigned
guide-strip-jump = Go straight to a strip with { $first } … { $last }; strip 1 is the top one
guide-app-tab-chords = { $next }, { $previous } and { $reopen } go to the app first; the desktop’s tab shortcuts here always work
guide-published-heading = Your shortcuts
guide-touch-intro = Three fingers move along windows and between strips; four fingers switch workspaces.
guide-touch-focus-next-window = Focus next window
guide-touch-focus-previous-window = Focus previous window
guide-touch-strip-above = Strip above
guide-touch-strip-below = Strip below
guide-touch-previous-workspace = Previous workspace
guide-touch-next-workspace = Next workspace
guide-touch-open-overview = Open overview
guide-touch-close-overview = Close overview
guide-browser-keys = In a browser tab, { $close }, { $new }, { $window } and { $switch } belong to the browser; use the keys shown here, or install Tilo as an app and they work in Tilo
guide-host-desktop-keys = This desktop runs in a window of another, and that one keeps Super; use the keys shown here, or open the desktop on its own screen and Super works in Tilo
shortcut-name-focus-previous-window = Focus previous window
shortcut-name-focus-next-window = Focus next window
shortcut-name-previous-tab = Previous tab
shortcut-name-next-tab = Next tab
shortcut-name-attach-tab-left = Move tab into group on left
shortcut-name-attach-tab-right = Move tab into group on right
shortcut-name-maximize-window = Maximize window
shortcut-name-restore-window = Restore window
shortcut-name-previous-strip = Strip above
shortcut-name-next-strip = Strip below
shortcut-name-previous-workspace = Previous workspace
shortcut-name-next-workspace = Next workspace
shortcut-name-move-group-left = Move group left
shortcut-name-move-group-right = Move group right
shortcut-name-resize-narrower = Make window narrower
shortcut-name-resize-wider = Make window wider
shortcut-name-move-group-to-previous-strip = Move group to strip above
shortcut-name-move-group-to-next-strip = Move group to strip below
shortcut-name-reopen-closed-tab = Reopen closed tab
shortcut-name-search = Search everywhere
shortcut-name-emoji-picker = Emoji
shortcut-name-workspace-overview = Overview
shortcut-name-quick-settings = Quick Settings
shortcut-name-lock = Lock screen
shortcut-name-toggle-fullscreen = Full screen
shortcut-name-detach-tab = Move tab to new group
shortcut-name-open-files = Open Files
shortcut-name-notifications = Notifications
shortcut-name-clipboard-history = Clipboard history
shortcut-name-ask-agent = Ask agent about selection
shortcut-name-say-something = Say something here
shortcut-name-report-problem = Report a problem
peek-apps = Apps
peek-agent-search = Agent and search
shortcut-switch-windows = Switch windows
shortcut-close-tab = Close tab
shortcut-new-window = New window
shortcut-duplicate-tab = New tab of this app
shortcut-strip-switcher = Strip switcher
shortcut-screenshot = Screenshot
shortcut-display-layout = Display layout
shortcut-capture-screenshot = Capture screenshot
shortcut-open-terminal = Open terminal
shortcut-picture-in-picture = Picture in picture
shortcut-save-recent-replay = Save recent replay
keyboard-shortcuts-resource = Keyboard shortcuts
keyboard-shortcuts-list = List shortcuts
keyboard-shortcuts-list-description = Every desktop shortcut with its current and default keys.

directory-title = Join a workspace
directory-search = Search public workspaces, or paste a link or code
directory-link-or-code = Join with a link or code
directory-loading = Looking for public workspaces…
directory-empty-title = No public workspaces yet
directory-empty = Type a site like tilo.sh and press Enter to see its workspaces.
directory-no-match-title = Nothing matches “{ $query }”
directory-no-match = Press Enter to look it up as a site.
directory-failed-title = Couldn't read the workspaces
directory-error-no-workspace = that site has no public workspaces to show
directory-error-unreachable = the site could not be reached
directory-error-unreadable = the site answered with something that is not a directory
directory-error-status = the site would not share its workspaces just now
directory-error-invitation-gone = This invite link no longer works. Ask whoever sent it for a new one.
directory-error-invitation-broken = that link does not open the invitation it names
directory-here-more = +{ $count }
directory-sites-unread = Some sites could not be read, so this list is short: { $error }
directory-listing-gone = That workspace is no longer listed. Read the site again.
directory-join = Join
directory-open = Open
directory-joining = Joining…
directory-join-named = Join { $name }
directory-joining-named = Joining { $name }
directory-open-named = Open { $name }
directory-try-again = Try again
directory-community-tag = { $host }'s own
directory-already-joining = You're already joining { $name }. It opens as soon as it's ready.
directory-join-failed = Couldn't join { $name }: { $error }
directory-join-unreachable = Couldn't finish joining { $name }. Check this computer's connection, and that the device keeping it is on.
directory-join-unreachable-line = Check this computer's connection, and that the device keeping it is on.
directory-code-failed = Couldn't join with that link or code: { $error }
directory-join-failed-line = Didn't join: { $error }
directory-here-now = { $count } here now
directory-active-today = Active today
directory-active-week = Active this week
directory-quiet = Quiet lately
directory-members = { $count ->
    [one] 1 member
   *[other] { $count } members
}
directory-joins-as = You join as { $role }
directory-role-viewer = a viewer
directory-role-commenter = a commenter
directory-role-editor = an editor
directory-role-moderator = a moderator
directory-role-owner = the owner
# Inviting people: the link into the workspace in front, and the links that
# still work.
invite-title = Invite people
invite-title-workspace = Invite people to “{ $workspace }”
invite-description = Make a link that brings someone into this workspace.
invite-close = Close
invite-refusal = You can't invite people to this workspace. Its owner decides who joins.
invite-role-label = They join as
invite-for-label = This link is for
invite-anyone = Anyone with the link
invite-joined = { $names } joined.
invite-joined-someone = Someone joined.
invite-create = Create link
invite-create-another = Create another link
invite-making = Making the link…
invite-link-label = The link
invite-copy = Copy link
invite-code-alt = The invitation link as a code to scan
invite-lasting-minutes = { $minutes ->
    [one] Works for the next minute.
   *[other] Works for the next { $minutes } minutes.
}
invite-lasting-hours = { $hours ->
    [one] Works for the next hour.
   *[other] Works for the next { $hours } hours.
}
invite-for-anyone = For anyone with the link
invite-for-person = For { $name }
invite-for-someone = For a person this workspace knows
invite-pending-title = Links that still work
invite-revoke = Take back
invite-copied = Copied
invite-revoked = The link no longer works.
invite-no-answer = No link was made: the workspace did not answer.
invite-failed = No link was made: { $reason }
invite-revoke-failed = The link was not taken back: { $reason }
session-resource-workspace-directory = Join a workspace
session-resource-invite-sheet = Invite people

dictation-title = Dictation
dictation-ask-title = Dictate into this field?
dictation-ask-body = The microphone listens once, only until you stop, and the audio stays on this device. Nothing is recorded before you allow it.
dictation-ask-caption = Your words go into the field you were in.
dictation-allow = Allow
dictation-deny = Not now
dictation-preparing = Checking the focused editable field…
dictation-loading = Loading local recognition. The microphone is off.
dictation-listening = Microphone on. Speak, then finish to insert.
dictation-live-preview = Preview: { $text }
dictation-stopping-microphone = Stopping microphone…
dictation-finishing = Microphone off. Finishing your text…
dictation-stopping = Stopping dictation…
dictation-finish = Insert
dictation-cancel = Cancel
dictation-recovery-title = The field took no words
dictation-microphone-off = Microphone off
dictation-recovery-too-long = The text is too long to insert in one step. It is kept privately for 10 minutes. Copy exports all of it to your clipboard; discard removes it.
dictation-recovery-vocabulary = Your personal dictionary changed. Start a new session to use the updated words. What was heard is kept privately for 10 minutes; copy exports it, discard removes it.
dictation-recovery-kept = Kept privately for 10 minutes.
dictation-copied = Copied. Paste it into the field you choose; the private draft stays until you discard it or 10 minutes pass.
dictation-copy-failed = The clipboard is unavailable. Your transcript is still kept privately; try copying again or discard it.
dictation-copy = Copy
dictation-discard = Discard
dictation-unavailable-title = Dictation isn't available
dictation-unavailable = Local dictation is unavailable. No text was inserted.
dictation-editable-required = Focus an editable field. Passwords cannot receive dictation.
dictation-unsupported-field = Dictation is not supported in terminal fields yet. Focus another editable field.
dictation-busy = The previous dictation is still stopping. Try again shortly.
dictation-target-changed = The field changed. Dictation was canceled without inserting text.
dictation-timeout = Dictation timed out. No text was inserted.
dictation-model-required = Install an approved local speech model before using dictation.
dictation-language-unavailable = This speech model does not support the requested language.
dictation-microphone-unavailable = Microphone access is unavailable. Check your input device.
dictation-vocabulary-unavailable = Your personal dictionary changed or became unavailable. Dictation stopped; start a new session.
dictation-audio-interrupted = Microphone audio was interrupted. No text was inserted.
dictation-close = Close
dictation-open-settings = Set up
session-resource-dictation = Dictation

display-sheet-title = Display
display-sheet-saving-layout = Saving display layout…
display-rejected = Couldn't apply this layout: { $reason }
display-sheet-a11y-description = Super+P or the arrows move between layouts and Enter applies the one they reach; 1 to 4 choose one at once, Escape closes.
display-mode-extend = Extend
display-mode-extend-detail = One desktop across every display
display-mode-mirror = Mirror
display-mode-mirror-detail = The same picture on every display
display-mode-builtin-only = Only this screen
display-mode-builtin-only-detail = External displays turn off
display-mode-external-only = Only external
display-mode-external-only-detail = The built-in screen turns off
display-sheet-one-display = No other display connected
display-sheet-one-display-detail = Connect one with a cable, or choose a wireless display.
wireless-heading = Wireless displays
wireless-share-audio = Share audio
wireless-stream = Stream
wireless-stream-auto = Auto
wireless-stream-fixed = Fixed
wireless-stream-fps = { $fps } fps
wireless-credential-label = Receiver PIN or password
wireless-credential-placeholder = PIN or receiver password
wireless-credential-hint = Leave blank unless the receiver asks. Enter connects.
wireless-scanning = Looking for displays…
wireless-scanning-detail = Keep the receiver awake and on the same network.
wireless-none = No displays found
wireless-none-detail = Check that Wi-Fi is on and the display is ready to cast.
wireless-search-again = Search again
wireless-try-again = Try again
wireless-device-detail = { $protocol }, { $detail }
wireless-connected = Connected
wireless-connecting = Connecting…
wireless-connect = Connect
wireless-stop = Stop
wireless-wait = Wait
wireless-protocols = Miracast, Google Cast, AirPlay and FCast
session-resource-display-sheet = Displays
session-resource-workspace-settings = Workspace settings

## Display change

## Dictation

## Shortcut guide

## What the keyboard's navigation rows move, and what else to know: windows,

## tabs, strips and workspaces read as the controller rows above name them

## The catalogue's shortcut names, which the guide lists

## Public workspaces

## Display sheet

## The system sheets the shell asks with on an app's or a service's behalf
portal-secret-incomplete = Fill in what the question asks first.
portal-allow = Allow
portal-deny = Deny
portal-allow-once = Allow once
portal-allow-session = Allow for this session
portal-allow-always = Always allow

## Access to a capability
portal-access-title = { $app } wants to use { $what }
portal-access-detail = Nothing is shared until you allow it.
portal-access-screenshot = your screen, as a picture
portal-access-screencast = your screen
portal-access-remote-desktop = your screen and your input
portal-access-camera = your camera
portal-access-microphone = your microphone
portal-access-speaker = your speakers
portal-access-location = your location
portal-access-print = your printers
portal-access-usb = your USB devices
portal-access-input-capture = your keyboard and pointer
portal-access-global-shortcuts = global keyboard shortcuts
portal-access-notification = your notifications
portal-access-secret = your saved passwords
portal-access-host-shell = the device's own shell
portal-access-generic = { $capability }
portal-access-network = the internet
portal-network-hosts = { $app } wants to reach these sites. Everyone in this workspace sees this and can take it back.
portal-network-any = { $app } wants to reach any website. Everyone in this workspace sees this and can take it back.
portal-network-site = Site
portal-network-calls = Calls may send audio and video to any internet address.
portal-network-site-domain = every address under { $domain }
app-network-declined-title = { $app } did not open
app-network-declined = You didn't let it use the internet here.
app-network-not-here-title = { $app } did not open
app-network-not-here = This computer isn't in that workspace.
app-network-not-kept-title = { $app } can't use the internet
app-network-not-confirmed = This device hasn’t received the network permission yet. Reopen the app when the workspace is connected.
agent-answers-not-kept-title = What { $agent } may do wasn't kept

## A package's native part
native-part-title = { $app } wants to run its own native program on this device
native-part-process = It runs as a process of its own, outside the app language's sandbox, with only what the app's own sandbox allows.
native-part-gpu = It uses the graphics card directly.
native-part-revoke = You can take this back in Settings, under Permissions. The rest of the app keeps working without it.
native-part-off-title = { $app } runs without its own program
native-part-off = You didn't let it run its own program on this device. The rest of the app works.
native-part-no-vulkan = Its program draws with Vulkan graphics, which this device doesn't have. The rest of the app works.

## The portal's other questions
portal-account-title = Share your identity with { $app }?
portal-account-detail = { $app } asks for your name and account identifier.
portal-email-title = Open the message { $app } prepared?
portal-email-detail = Check the message before it is handed on.
portal-email-to = To: { $addresses }
portal-email-cc = Cc: { $addresses }
portal-email-bcc = Bcc: { $addresses }
portal-email-subject = Subject: { $subject }
portal-email-attachments = Attachments: { $count }
portal-background-title = Let { $app } keep running?
portal-background-background = Run in the background
portal-background-running = Run while its window is open
portal-background-active = Run only while it is in front
portal-wallpaper-title = Set the wallpaper { $app } asks for?
portal-wallpaper-detail = { $app } changes { $where }.
portal-wallpaper-background = your desktop background
portal-wallpaper-lockscreen = your lock screen
portal-wallpaper-both = your desktop background and lock screen
portal-print-title = Let { $app } print “{ $title }”?
portal-print-detail = { $copies ->
    [one] 1 copy, to the printer you choose.
   *[other] { $copies } copies, to the printer you choose.
}
portal-screenshot-title = Let { $app } take a screenshot?
portal-screenshot-detail = It gets one picture of the screen as it is now.
portal-usb-title = Give { $app } USB devices?
portal-usb-detail = { $app } gets the ticked devices until it stops asking or one is unplugged.
portal-app-choice-title = Open with what?
portal-app-choice-detail = { $app } wants to open { $what }
portal-app-choice-detail-any = Choose the app that opens it
portal-launcher-title = Let { $app } add “{ $name }” to your apps?
portal-launcher-detail = The image it supplied has been checked.
portal-launcher-app-icon = The app's own image
portal-launcher-monogram-icon = Tilo monogram
portal-launcher-web-icon = Tilo web icon
portal-launcher-bad-name = Give the launcher a name, without control characters.
portal-shortcuts-title = Let { $app } set global shortcuts?
portal-shortcuts-detail = Choose a row, then press the keys. Backspace clears it.
portal-shortcut-reserved = Reserved by Tilo. Choose another.
portal-shortcut-taken = Used by { $app }. Choose another.
portal-share-title = Share your screen with { $app }?
portal-share-detail = { $app } sees what you share, and nothing else.
portal-remote-title = Let { $app } control this computer?
portal-remote-detail = { $app } sees the screen you share and drives the input you allow.
portal-remote-devices = It asks to control: { $devices }

## Administrator authentication
portal-auth-heading = Administrator access
portal-auth-approve = Authenticate
portal-auth-cancel = Cancel
portal-auth-ended = Authentication ended unexpectedly.
portal-auth-rejected = That password was not accepted.

## The questions the session shows on the portal sheet: apps' access, the

## administrator's, a network's secrets and a device pairing.
portal-connect = Connect
portal-remember-device = Remember on this device
portal-secret-required = Fill in every required field.
portal-secret-wifi-length = A Wi-Fi password is 8 to 63 characters, or 64 hexadecimal digits.
portal-sim-unlock-failed = The SIM could not be unlocked. Try again.
portal-sim-pin-wrong = That PIN is wrong.
portal-sim-puk-title = SIM locked
portal-sim-puk-lead = Too many wrong PINs locked the SIM for “{ $network }”. Enter the PUK from the SIM’s card holder and choose a new PIN.
portal-sim-puk-wrong = That PUK is wrong.
portal-network-this-network = this network
portal-network-password = Password
portal-network-key = Key
portal-network-user-name = User name
portal-network-private-key-password = Private key password
portal-network-anonymous-identity = Anonymous identity (optional)
portal-network-wifi-title = Wi-Fi password required
portal-network-enter-password = Enter the password for “{ $network }”.
portal-network-wired-sign-in-title = Wired network sign-in
portal-network-sign-in-title = Network sign-in
portal-network-sign-in-lead = “{ $network }” needs your user name and password.
portal-network-vpn-title = VPN sign-in
portal-network-vpn-lead = Enter the secrets for “{ $network }”.
portal-network-sim-pin-title = SIM PIN required
portal-network-sim-pin-lead = Enter the PIN to unlock the SIM for “{ $network }”.
portal-network-sim-pin = SIM PIN
portal-network-mobile-title = Mobile broadband password required
portal-network-dsl-title = DSL password required
portal-network-retry = The last attempt did not work. Check it and try again.
portal-network-wps = You can also press the WPS button on the router.
portal-network-cert-pinned = The network's certificate is checked against this connection's certificate authority.
portal-network-cert-pinned-domain = The network's certificate is checked against this connection's certificate authority. It must belong to { $domain }.
portal-network-cert-system = The network's certificate is checked against the system's trusted authorities.
portal-network-cert-system-domain = The network's certificate is checked against the system's trusted authorities. It must belong to { $domain }.
portal-network-cert-unchecked = The network's certificate is not checked. Only continue on a network you trust.
network-cannot-join-title = Couldn't join { $network }
network-cannot-join-body = Enter the password to connect.
network-cannot-join-action = Enter password
bluetooth-prompt-title-confirm-passkey = Does { $device } show this code?
bluetooth-prompt-title-display = Type this on { $device }
bluetooth-prompt-title-request-passkey = Enter the code shown on { $device }
bluetooth-prompt-title-request-pin = Enter the PIN for { $device }
bluetooth-prompt-title-confirm-pairing = Pair with { $device }?
bluetooth-prompt-title-authorize-service = Let { $device } connect?
bluetooth-prompt-explain-confirm-passkey = Compare it with the code on the other device. If they differ, something else is trying to pair, so say no.
bluetooth-prompt-explain-display = Enter this code on the other device to finish pairing.
bluetooth-prompt-explain-request = The code is shown on the device you are pairing. Many keyboards ask you to type it and press Enter.
bluetooth-prompt-explain-confirm-pairing = This device cannot show a code to compare, so there is nothing to check against. Only continue if you started this pairing yourself.
bluetooth-prompt-explain-authorize-service = A device you have already paired is asking to use a new service. Paired devices can send input and audio to this machine.
bluetooth-prompt-digits-entered = { $entered } of 6 digits entered
bluetooth-prompt-service = For { $service }
bluetooth-service-audio = audio
bluetooth-service-calls = calls
bluetooth-service-remote-control = media controls
bluetooth-service-input = input
bluetooth-service-contacts = contacts
bluetooth-service-messages = messages
bluetooth-service-files = file transfer
bluetooth-service-network = network sharing
bluetooth-prompt-cancel = Cancel
portal-allowed-title = Allowed for good
portal-allowed-detail = { $app } may now use { $what } without asking. Take it back to make Tilo ask again next time.
portal-revoke = Take back



## Tilo's API at the login's socket: a program of this login asks to act as the
## person, and only the person's yes to that program lets it.
api-program-admission = Let { $program } act as you
api-program-admission-detail = The program at { $path } asks to use Tilo as you: to read and change what is in your workspaces. Allow it only if you started it.
api-program-declined = You didn’t let this program act as you.
api-program-unidentified = This computer couldn’t tell which program connected, so it isn’t served.
agent-forward-device = Choose a device to connect to.
agent-forward-confined = Agents in this environment can only work on this device.
agent-forward-ended = This session is ending. Reconnect after signing in.
agent-key-invalid = This agent key is invalid.
api-program-nobody-asked = Nobody here can let this program act as you yet, so it isn’t served.

## The shortcut catalogue on the action API: every desktop shortcut with its

## live and default chords, as the shortcut guide shows them.

## An agent asks its person something in its own words: a decision, or

## something only they know.
agent-ask-title = { $agent } asks you
agent-ask-send = Send
agent-ask-decline = Don't answer
agent-ask-not-now = Ask me later
agent-ask-secret-title = { $agent } needs a password from you
agent-ask-password = Password
agent-ask-sign-in = Sign in
agent-ask-notice-app = Agents
agent-ask-answer = Answer
agent-ask-pick = Pick an answer.

## The collaboration network's own questions: an agent on a workspace host

## asks its person to allow one action.

## What each sheet's resource is called, keyed by its kind with separators

## as dashes (`power.session` is `power-session`). The label a sheet declares

## is the English text here, so a desktop in another language names the

## resource it publishes in that language.
power-session = Power
workspace-settings-document-access = Data access
workspace-settings-document-label = Applies to
workspace-settings-access-all-apps = All workspace apps
workspace-settings-access-app-default = { $app } defaults
workspace-settings-document-everyone = Everyone
workspace-settings-document-inherit = Inherit
workspace-settings-document-no-access = No access
workspace-settings-document-view = Can view
workspace-settings-document-edit = Can edit
workspace-settings-document-empty = There are no shared documents to manage.
workspace-settings-custom-roles = Custom roles
workspace-settings-create-role = Create role
workspace-settings-role-name = Role name
workspace-settings-rename-role = Rename
workspace-settings-save-role = Save role
workspace-settings-delete-role = Delete this role?
workspace-settings-delete-role-detail = Its permissions and member assignments will be removed.
workspace-settings-keep-role = Keep role
workspace-settings-delete-role-confirm = Delete role

## What a program's question shows on the asking view.
portal-auth-action = Action
portal-network-asker = Network
portal-sim-puk = PUK
portal-sim-new-pin = New PIN
portal-sim-new-pin-again = New PIN again
portal-sim-pins-differ = The two new PINs differ.
portal-sim-attempts-left = { $count ->
    [one] 1 attempt left
   *[other] { $count } attempts left
}
portal-launcher-name = Name
portal-files-title = Choose files for { $app }
portal-files-writable-folder = { $app } will be able to change what is in the folder you choose.
portal-usb-writable = { $device } (can be written to)
bluetooth-prompt-code = Code

## The agent socket: a confined environment's programs work in its workspace.
agent-environment-no-workspace = There is no workspace here to work in.
api-program-in-environment = { $program }, in the environment “{ $environment }”
agent-environment-workspace-refused = You can’t let an agent work in that workspace from here.
agent-environment-workspace = A program in an environment works in that environment’s workspace only.
agent-environment-workspace-gone = The workspace this program asked to work in is gone.

## A program of this login asks to work in a workspace as an agent.
agent-admission = Work in “{ $workspace }” as the agent { $agent }
agent-admission-detail = The workspace saves the role you choose. You can change it in Settings.
agent-admission-known = { $agent } already works in this workspace. Admitting it again keeps the answers you gave it.
agent-admission-now = What it may do now
agent-admission-custom = Its permissions are set one by one in this workspace’s settings
agent-preset-observer-name = Observer
agent-preset-contributor-name = Contributor
agent-preset-operator-name = Operator
agent-preset-observer = An { $role } can only read.
agent-preset-contributor = A { $role } can read and make changes you can undo. It asks before acting outside Tilo.
agent-preset-operator = An { $role } can read, make changes and act outside Tilo. Required confirmations still apply.
# The capture studio: what became of a screenshot on its way to one of the
# person's other devices or into this workspace's files, and why a capture the
# person took did not come out as they asked. The studio's words are its own
# resource's, which the session publishes.
session-resource-captures = Captures
screenshot-send-saving = Saving to this workspace's files…
screenshot-send-sending = Sending to { $device }…
screenshot-send-offered = Offered to { $device }; accept it there to save
screenshot-send-saved = Saved to this workspace's files as { $name }
screenshot-send-sync-off = Device sync is not running
screenshot-send-offline = That device is no longer online
screenshot-send-gone = The screenshot { $path } is gone
screenshot-send-not-kept = There is no screenshot to send
screenshot-send-no-folder = { $path } has no folder
screenshot-send-no-workspace = This session has no workspace open
screenshot-send-no-file-name = { $path } has no file name
screenshot-send-create-failed = Cannot create { $path }: { $error }
screenshot-send-save-failed = Cannot save to this workspace's files: { $error }
screenshot-send-too-many = Every name in { $path } is taken
screenshot-send-too-large = A Nearby send carries up to { $limit }; this screenshot is { $size }
screenshot-send-refused = The screenshot was not offered: { $reason }

capture-failed-recording-not-started = A recording was not started: { $why }
capture-failed-recording-stopped = The recording stopped: { $why }
capture-failed-replay-not-started = The last half minute could not be kept: { $why }
capture-failed-replay-stopped = The last half minute is not kept any more: { $why }
capture-failed-sound-lost = The recording carries no more sound: its source stopped
capture-failed-not-taken = A screenshot was not taken: { $why }
capture-failed-not-written = Couldn't save the screenshot: { $why }
capture-failed-not-written-permission = Tilo can't write to { $folder }
capture-failed-not-written-no-room = there's no room left in { $folder }
capture-failed-not-written-read-only = { $folder } is read-only
capture-failed-not-written-folder = there's no folder at { $folder }
capture-failed-not-written-other = the system wouldn't let Tilo write to { $folder }
capture-failed-not-copied = A screenshot was saved, but not copied: { $why }
capture-failed-not-read = A screenshot was not copied: { $why }
capture-failed-not-marked = Couldn't open the screenshot for marking up: { $why }
capture-failed-clip-not-saved = A clip of what just happened was not saved: { $why }
capture-failed-not-opened = { $path } could not be opened: { $why }

captures = Capture studio
so-tilo-captures-annotate = Annotate the last screenshot
so-tilo-captures-choose = Choose what the bar makes
so-tilo-captures-open = Open Capture studio
so-tilo-captures-pause-recording = Pause recording
so-tilo-captures-record = Record the screen
so-tilo-captures-resume-recording = Resume recording
so-tilo-captures-save-replay = Save the last half minute
so-tilo-captures-screenshot = Take a screenshot
so-tilo-captures-keep-replay = Keep the last half minute
so-tilo-captures-stop-replay = Stop keeping the last half minute
so-tilo-captures-send = Send the last screenshot
so-tilo-captures-copy-last = Copy the last screenshot
so-tilo-captures-open-last = Open the last capture
so-tilo-captures-reveal-last = Show the last capture in Files
so-tilo-captures-dismiss = Put the capture studio away
so-tilo-captures-stop-recording = Stop recording
so-tilo-captures-markup-undo = Undo the last mark
so-tilo-captures-markup-redo = Redo the last undone mark
so-tilo-captures-markup-keep = Keep the marked picture
so-tilo-captures-markup-copy = Copy the marked picture
so-tilo-captures-markup-cancel = Close the markup editor

## Why the session refuses an app what is not its own: the notification centre's
## and its banners' verbs.

notification-app-holds-back = An app can’t hold banners back.
notification-app-priority-contacts = No app but Contacts sets the priority contacts.
notification-app-clears = An app can’t clear the notification centre.
notification-app-undoes-clear = An app can’t bring back what was cleared.
notification-app-closes-reading = An app can’t close the notice being read.
notification-app-posts = An app posts its own notifications, never the session’s.
notification-none-by-id = No notification is { $id }.
notification-not-on-screen = Notification { $name } is no longer on screen.
notification-none-on-screen = No notification is on screen.
notification-none-in-group = No notifications are listed under that group.
