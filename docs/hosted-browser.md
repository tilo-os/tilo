# Hosted Browser

Hosted Browser is designed to run pages in the workspace's Linux VM. Agents
drive them through Browser's page actions. The ordinary desktop Browser runs
each reader's own page and offers an optional read-only view. The confined VM
still needs the launch and discovery work described in [The paint path](#the-paint-path).

## Where it runs

Each hosted workspace has **one VM** on the VM hosts
(`crates/vm/linux-vm/src/hosted`), from **one guest image**
(`os/Containerfile.hosted-guest`, pinned as `HOSTED_GUEST_X86_64_REF` in
`os/hosted-guest-snapshot.env`): the workspace's toolchains, and a headless
Tilo session (`--backend headless`, drawing on the CPU: the hosts have no
GPU) with Browser and the Chromium engine runtime it requires.

- **The browser is a process in that VM.** The first browser action wakes
  the VM if it sleeps and starts the session through the guest agent
  (`/usr/libexec/tilo/browser-session`). The session runs as `tilo-browser`,
  an account with no sudo, no shell and none of the tenant's files, with
  Chromium's own sandbox and site isolation on.
- **It ends by itself**: ten minutes without page activity, or two hours
  alive (its device certificate lasts that long). It is asked to end with
  `SIGTERM`, and the VM then sleeps like any idle VM.
- **New VMs are clones.** A host keeps one template per VM size in use: a
  VM booted once from the guest image, its page cache filled with the
  session's, Browser's and Chromium's files, snapshotted and kept read-only.
  A workspace's first wake restores a clone of it: its disk a reflinked copy
  of the template's, its memory file the template's own, mapped privately,
  so the host keeps one copy of every page no clone wrote. A clone's first
  suspend copies that file before writing into it. The template ran no
  session and holds no identity; each clone's session is handed its
  workspace's at the hand-off, the VM generation ID reseeds each clone's
  randomness when it is restored, and its clock is set from the host's as it
  wakes, so the certificate the server issued moments earlier is valid there.
- **Logins persist per workspace.** The profile (cookies, storage) is kept
  among the workspace's own files on the VM host
  (`.tilo/browser/profile.tar.gz`), which sync, encrypted, through the
  workspace like any of its files. The session restores it before it starts
  and writes it back, whole, when it ends. The device's identity, its secrets
  and Chromium's caches are never saved.

The session is **a device of the workspace**, and the narrowest one there
is: the server certifies a fresh device for it, confines it to that workspace
and that window's record (see [Isolation](#isolation)), and refuses it once
the session stops. Only a stand-in may certify a device, and the workspace's
customer gives the host none, so the session is a device of the **host's own
person**, the one whose root the deployment holds (its root file): the host
makes itself that person's stand-in at start and certifies its sessions with
it. That device sits in the customer's workspace, but the server confines it
to the one Browser record and its page track; page actions on it still run
as the calling agent, for the workspace's person. The placement record
identifies the confined window. Its live provider publishes a separate
`tl:so.tilo.browser:<page-id>` for the page in that window. Opening waits
for the provider to expose the page and returns its address. Page actions
such as `read_page` are routed to that provider and page under the original
caller's grants. A stale page address cannot control a replacement window.

### git

`git` in the VM commits as whoever asked for the command, a person or an
agent: the programs a command line runs record them as their author and
committer, by the name the workspace names them by and their address in it,
`<name>@<host>` (`ada@eu1.tilo.sh` for a workspace on `eu1.tilo.sh`, or
`ada@team.tilo` for one whose host publishes no site of its own). Two
people sharing the workspace's machine and its shell commit as themselves,
and an agent's own commits name the agent. Someone the workspace has not named
signs as a Tilo member, never as a key.

Cloning or pushing over https needs a token. git takes it from the
environment (`os/hosted-guest/git-credential-tilo`, set system-wide in
`/etc/gitconfig`), so the token is never written into the VM:

| Variable | What it is | Without it |
| :--- | :--- | :--- |
| `TILO_GIT_TOKEN` | A token for the host, granted from the workspace's vault by its owners (`TILO_GIT_TOKEN_FILE` names a file holding it instead) | git is left to its own prompt |
| `TILO_GIT_HOST` | The host the token is for (`code.tilo.so`) | the helper answers no host, so no token is offered anywhere |
| `TILO_GIT_USER` | The username the token is used with | `git` |

The helper answers a `get` for `TILO_GIT_HOST` alone: a repository at any
other https host is never handed the token, and git then prompts for one as
on a device.

## Linux apps

The same VM runs the workspace's Linux programs with windows: a Fedora
package such as gnome-text-editor, LibreOffice or GIMP, installed with `dnf
install` like on any Fedora machine. The guest carries Xwayland and two small
terminals (foot for Wayland, xterm for X11), so there is a windowed program to
open before anything is installed.

- **Opening one** is `app.so.tilo.linux#open` naming the app's desktop file
  (`linux#open app=org.gnome.TextEditor`), from a window or an agent's key.
  The open makes the workspace's `so.tilo.linux` record, and the device that
  takes the workspace's Linux turn
  starts the app (`tilo_action_services::linux_apps`), asking its hosted-VM
  service (`Request::OpenApp`).
- **The apps session.** The first app starts a second headless Tilo session
  in the VM, `/usr/libexec/tilo/apps-session`, beside Browser's and never the
  same process: it runs **as the tenant** (uid 1000), with Xwayland for X11
  programs, and its compositor is the app's display. It is handed the same
  material Browser's session is (a fresh device of the workspace, confined to
  the `so.tilo.linux` record; it reads the workspace's own document and writes
  none of it) and reads every
  later line of its input as one app to start. Nothing of it is in the warm
  template: it starts on demand, after the clone woke.
- **Its windows are the workspace's.** Each window the app maps is a tab in
  the workspace's layout, shared with the workspace's members the moment it
  opens: members see it in their windows, in the desktop app and on the web
  page, and those the workspace lets edit drive it with their
  keyboard and pointer. The session does not write the share itself: it asks
  the server (`tilo_action_services::environment_device`), which writes the
  share's grants as the workspace's host, as it writes a web page's share,
  once it has checked the window's id was minted under that device's own
  salt — a confined device shares its own windows and nobody else's. Its frames travel the
  workspace's live session, the same MoQ path a call's pictures take, through
  the relay; keys, pointer, scroll, text and clipboard go back to the window
  the same way.
- **It ends** when its last window closed and the idle limit passed, at the
  device certificate's two hours, or when the VM sleeps.

A Linux app is a **Linux action**: an account without a card is refused the
open with `no_payment_method` and the step that adds one, before anything
wakes or starts; with a card the VM's time is billed from then on, as for a
command.

## Isolation

- **The tenant's apps are not Browser's.** The Linux apps session and its
  apps run as the tenant; Browser's session runs as `tilo-browser`, whose home
  (the profile) the tenant's programs cannot read. The apps session's device
  reaches the `so.tilo.linux` record and reads the workspace's document, not
  Browser's record or page.
- **One VM per workspace.** No workspace or account shares a VM, a disk, a
  profile, a device or a process with another. A page that gets out of
  Chromium's sandbox lands in an unprivileged account inside a jailed
  microVM.
- **What leaves the VM** is what leaves any device in the workspace: the
  Browser record's changes, action answers, the page's display list for the
  members viewing it, and, for `capture_page`, a picture of the page.
- **Egress is the public internet and the server.** The hosted VM network
  drops private, shared, link-local (the metadata endpoint), loopback,
  multicast and reserved networks and Azure's platform address. Every VM is
  given exactly one more destination, the relay its session joins through
  (`--server-endpoint`, from `TILO_VM_SERVER_ENDPOINT`), over UDP and TCP; a
  relay on the host's own loopback (a local stack) is reached at `10.0.2.4`.
  IPv6 is off.
- **Limits** are the VM's: its size's CPU and memory in the jail's cgroup,
  200 Mbit/s each way.
- **The session's device reaches one record and one page.** A page may hold
  the device's key, so the server confines it to what its window is: the one
  Browser record the open made (`tilo_workspace_service::environment`), decided where
  the server certifies the device. In the state protocol it is replayed and
  handed only that record's channel and may write no other; on the live
  session it publishes its own device namespace (its presence, its
  windows and its pages) and is offered no one else's track; a remote action
  it sends is refused unless it answers the page action the server handed it
  or asks the server about itself (below). It still receives the workspace's
  own document (the layout, which a session needs to join) and the server's
  governance and sealed checkpoint frames, none of which it can open beyond
  its record, and what it writes of that document — its view, a grant — is
  neither kept nor forwarded. This is the server's register beside the
  agent register, not a delegation and not a certificate capability.
- **It is lent its own streams' keys, and holds no one else's.** Whatever
  the device publishes on the live session is sealed, and the workspace's media
  keys open every call, presence and window of the workspace, so the device
  is never given them. It asks the server instead, which certified it and
  holds the workspace's keys: the server derives, at the workspace group's
  current epoch, the per-sender keys of that one device's
  presence, window and page streams (`key_group::SenderMediaKeys`),
  exactly the keys a member derives to open them, seals them to the device's
  key so nothing that carries the answer into the VM reads them, and answers
  only the device it placed in that workspace. The session seals its tracks
  with them (`tilo_live::frame::LiveKeys::Sender`) and opens nothing with
  them: no other device's stream, and no stream of its own beyond those.
  When the workspace's membership moves the epoch, the live session is cut and joins
  again on the keys the server lends then.
- **It is handed a vault item's text only for a fill the server asked it for.** A turn the
  server carries out for a person's own agent may have a field of the page filled from an item
  of that person's vault, by reference. The server hands the window Browser's own
  `fill_page_secret` of its page record; the Browser's page engine asks the VM's daemon for
  the login for the site it committed, naming the running call; for a call the server made
  itself the daemon asks the server for the item's text
  (`tilo_action_services::environment_device`, `use-item`), while a fill the person asked for
  on their own device is decided by the vault's own rule for them, as on any device; and the
  server
  answers only the Browser's own device, only for a fill it handed that device, naming that
  item, and once, after the vault's own rule (the item belongs to exactly that origin) and the
  person's leave, which the first fill at a site asks for in the conversation. The text is
  sealed to the device's key for that one fill and that one site, so nothing that carries the
  answer into the VM reads it. Whoever holds that key opens it: the residual risk below.
- **The residual risk is the key itself:** the workspace's own agent has sudo
  in the VM and can copy the browser device's key. What it gets reaches only
  the Browser record and its page track (no power the agent does not already
  have there) and is refused on every protocol once the environment stops, or at
  most two hours later, when the certificate ends; the server keeps that
  refusal in its own state, so a restart neither widens it nor forgives it.
  The server sees the stop from the device's own sessions, and cuts their
  connections.

## Placement and routing

A workspace's Browser runs where its shells run: on the device that takes the
workspace's Linux turn
([`environments.rs`](../crates/core/tilo-runtime/src/device/environments.rs)):

1. Someone opens Browser: a person in their window, or an agent with a scoped
   key calling `app.so.tilo.browser#open`. The host answers the open as a
   provider on its device's one dispatch, publishing
   `app.so.tilo.browser#open`, and opens the workspace's Browser record for
   it; a host that places no window registers no provider, and an open of
   Browser is refused in words that say it does not open there. The server
   asks the workspace's devices to take the turn; while none that runs Linux
   takes it, the open waits and says so once.
2. The device that takes it opens Browser with the material below, asking its
   hosted-VM service, which wakes the VM and starts the session.
3. The session joins the workspace and opens the window in a visitor profile.
   Opening Browser again attaches to it once its page is ready.

### What the session in the VM is handed

One object (`tilo_server_protocol::hosted::Material`), written to the
session's standard input as one line:

| Field | What the session does with it |
| :--- | :--- |
| `workspace`, `workspace_id` | The workspace it joins. |
| `record` | The Browser record to open the window on. |
| `device`, `secret` | Its device certificate and signing key: its identity. |
| `relay` | The server's endpoint, at the one address the VM reaches it by (the VM host rewrites the address, nothing else). |
| `user_public_key` | The person the workspace belongs to. |
| `account` | Who pays, as the server counts it. |

It reports on its standard output: `ready`, then `up <provider>` once the
window is live (the provider its page actions are addressed under), then `used` whenever
the page is used.

An agent's calls go to the workspace host's device. So the server lists
the hosted Browser window among what runs in the workspace, as it lists the
records it serves itself, and answers the window's provider on the same
dispatch — registered while the window is up and withdrawn when it stops —
handing a listing of what it offers, or a page action, to the device holding
it, as it already carries remote actions between a workspace's devices. The
window's answers reach the caller as the host's, the device it asked. The
action runs on the window, and History records it as the caller's: the agent's
run, for the person it acts for. A device that addresses the window itself
hears the window.

The window opens for an agent rather than for the person: it browses as a
visitor, on a fresh profile of the VM's own, so an agent reads and fills the
page it opened without anyone being asked, and what acts on the page still
asks. Nobody stands in front of a window in a VM, so the session there
refuses a page action for want of the person's answer, and the server puts
the question to the person's approving devices itself
(`CertificationProtocol::confirm`, five minutes for this one invocation)
while the caller waits: a caller needs nothing beyond asking and following
what it asked for. Allowed, the server hands the same invocation to the
window again carrying the person's approve of the asked record it was kept
as, and the session runs the action once. Denied or unanswered, the invocation ends
refused and nothing runs. That is the approval before `submit_page`.

**Every departure is that same approval, however it was triggered.** In a
window opened for an agent the engine stops the page where it was about to
send something and holds it there: a form submission — a submit button, Enter
in a field, the page's own `submit()` or `requestSubmit()` — any navigation or
`fetch`/`XMLHttpRequest` with a method other than `GET` or `HEAD`, from the
page or a frame of it, a download, and what a payment flow sends. The page
stays as it was filled and nothing leaves: the request is paused, not dropped,
so the person who allows it sends exactly what was filled in. The page action
whose run reached the hold answers that it needs the person and states the
departure it holds — the page it leaves from, what it does, the method, where
it goes and the picture of the filled page — so the question the host puts to
them names what leaves, as it does for a departure the page started on its
own. Beside the departure the answer states the number the window holds it
under (`browser.held`), outside the departure's parts: the caller learns which
hold waits, and the person asked what leaves is not shown a number. Their
allow releases that one request — the invocation does not run the
page action again — while a denial or a question nobody answers drops it and
leaves the page as it was. Such a hold is the
invocation's, and the window publishes no second way to answer it, so nobody
is asked about one departure twice.

A departure no action asked for, such as a page posting on its own or a
download the page started, waits on nobody's invocation. The window publishes
it as the wait it is — the Browser's own `let_leave` of its page record,
bound to the number the window holds it under and stating it as the argument
a caller names. The number is the window's own, one per
hold: a request and a download the engine counts alike are two holds with two
numbers. The session in the VM reports each hold the window publishes to the
server, naming that invocation. The departure travels with the row, so the
question names what leaves and not only a name for it: the page it leaves
from, what it sends and where (`send the form to https://visa.example
(POST)`), and the filled page as a picture the window kept in the workspace's
content store, which the person's device draws before they allow it. The server
puts it to the person as it puts any page action, and their answer comes back
to the session as the confirmation their allow runs it with: the same answer
a page action carries, for that one request. Denied or unanswered, nothing
leaves and the page stays as it was filled. Any of the person's own devices,
their agent's under its grants among them, may ask for `let_leave` too, and
it is always put to the person; another member's device is refused. A release
is counted once: where the page action whose run made the page hold it was
counted, its count covers the release, and otherwise the release counts when
it runs. A person's own window holds none of this: what they click leaves as
they click it.

The tab's record says what was held, whose action reached it and how it
ended: let leave and by whom, kept as it is, or dropped and why: nobody
answered, as many as the window asks about already waited, or the page it
was held on went away ([web page actors](architecture/web-page-actors.md)).

A key can carry the authority to operate the pages its workspaces' Browser
holds without asking each time: the person ticks **Operate web pages in
Browser** where they make the key (it is ticked unless they say no, and a key
minted from a key keeps its answer), and the key's certificate carries it.
Holding it, the server answers for the person on the page actions that
operating a page is — `navigate`, `fill_page`, `select_page`, `click_page`,
`press_page`, `scroll_page`, `drag_page` and `pointer-path`/`pointer-page` —
handing the key's own signed call to the window over the link the window holds
to it, with a confirmation. The session takes that word from the host that
placed it alone — the server it was handed, over that server's link, for the
workspace it was placed in — and refuses it from any other device, so the
window runs the action at once, as that key's agent, and the server counts it. A hold is untouched by it: the
engine still stops the page where it was about to send something, answers
that invocation that it needs the person, and only their own answer releases
that one request, so a key that clicks a submit button still waits for them.
It answers for nothing else either:
`submit_page`, filling in a file or a password, and everything else Browser
holds for the person still asks them, a key without the scope is asked about
every page action, and revoking the key ends it with the key's certificate.
Where the person sees it: the entry's grants page says it on the key, and the
lists of agents let in — the Tilo overview and the Console's Connect page —
say it on the agent's row as it reads the key's certificate at the entry, with
the same Revoke.

The page action is counted once the window answers that it ran, so an
action the person did not allow is never counted.

## The paint path

On a verified workspace device the presenter chooses **Share live with workspace**
and each authorized viewer chooses **Watch live**. While someone watches, the session publishes
the masked display list from `crates/platform/paint-stream` on the window's
page track. The viewer draws that page locally. Leaving or losing the
grant clears its contents, including accessible text. A viewer cannot send
input through this stream. The agent's actions still follow the separate
permissions on the live provider. A private window cannot offer this view.

The confined VM has two additional requirements. It has no local workspace
copy, and its shell requests go to the host while its launch queue lives on
the guest. A viewer also needs a verified association between the placement
and the publishing device. Until both are available, a successful placement
or page action alone does not establish that a member can watch that VM.
Ordinary workspace membership and page grants still apply.

## Billing

Per action, not per VM:

- **Browser actions** are counted per account and billing period in the
  server's log. The plans file sets the free allowance
  (`sells.browser_free_actions`: 300 a month on tilo.sh). Past it, an account
  without a card is refused with `no_payment_method` and one next step,
  `add_payment_method`. An action the person did not allow is never counted.
- **Linux actions** need a card on a host that sells VMs: a workspace
  without one still gets its VM for Browser, but a Linux command in it is
  refused with `no_payment_method`. The VM's time is billed per second from
  the first Linux action until it sleeps; time it spends only holding the
  Browser is not.

## Cost

Measured with `t test hosted-vm-measure` (the VM host image and this
checkout's guest on a KVM machine; small VMs, a one-form page open in each),
over two runs; the slower ends are from a run on a fully booked build node:

| | Cold (booted) | Clone of the template |
| :--- | ---: | ---: |
| Wake to the agent answering | 4.5–5.6 s | 0.12–0.86 s |
| Engine start to `ready` | 5.9–7.6 s | 2.4–5.7 s |
| Engine start to the page's first frame | 6.6–8.6 s | 2.7–7.0 s |
| Host memory with the page open (PSS) | 615–700 MiB | 320–330 MiB |
| … of which shared with the template | none | about 210 MiB of 530–545 MiB RSS |

A D4s_v5 leaves its VMs 14 GiB: the whole node's 16 GiB less the 2 GiB a
host keeps for itself.

The host admits a VM by what it really takes, not by its size: the processes
of each running VM are read every second (their proportional set sizes, which
split what clones share between them), and a new VM is counted at what a clone
costs until it has been measured, plus a little over a third of that again as
headroom. So one node holds 43 such workspaces where counting a small VM at
its size ran 3, and a workspace that only holds its Browser no longer counts
the same as one compiling. A VM that does compile counts what the compiler
takes, as it takes it.

Per hour, at westus2 prices of November 2026 (`clusters/azure-tilo-sh` in
the infra repo), for a workspace with Browser open:

| Node | Price | Counted at its size (small, 4 GiB) | By what a clone takes (about 325 MiB) |
| :--- | ---: | ---: | ---: |
| Warm D4s_v5 (always up, already paid) | $0.192/h | 3 VMs: $0.064 each | 43: $0.0045 each |
| Overflow D16s_v5, on demand | $0.768/h | 14 VMs: $0.055 each | 194: $0.004 each |
| E16as_v5 on Spot, once quota is granted | $0.167/h | 31 VMs: $0.005 each | 396: $0.0004 each |

Under pressure — the node's free memory under the host's reserve — the guests'
balloons are asked for memory back a step at a time before any wake is
refused, and no workspace's VM is ever killed to make room.

Browser-only workspaces are mostly idle, so CPU limits a node well before
memory does in the right-hand column. A ten-minute visa form costs about a
fifteenth of a cent on demand, and a hundred-and-fiftieth of a cent on Spot.

## Running it

A host that places workspaces (the daemon, with the workspaces its server
configuration lists under `[[kept]]`) serves their Browser with
`TILO_HOSTED_ACCOUNT` and `TILO_HOSTED_VM_SIZE` (as for shells), plus
`TILO_HOSTED_BROWSER_SERVER` (`KEY@HOST:PORT`, the public address sessions
reach it at), `TILO_SERVER_BROWSER_ACTIONS` (the action log) and
`TILO_HOSTED_PLANS`. A host that holds its person's root makes itself their
stand-in from it at start, and keeps it in its state.
A VM host serves Browser in its VMs when `TILO_VM_SERVER_ENDPOINT` is set; it
keeps its templates under its state directory by itself.
