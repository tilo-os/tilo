# Headless testing: captures, control, and a desktop with no display

This guide covers testing Tilo **without opening a window**: a session on the offscreen backend, the control socket that drives it, the Python harnesses that put the tree's own apps in it, and the ways to measure what the frame loop does. Every command below writes PNG and JSON to disk; nothing needs a display server attached to your terminal.

## Quick reference (one command per workflow)

| Goal | Command |
|---|---|
| **Open ONE standalone native app window** (no nested Tilo OS shell) | `cargo app notes` (`--no-build` to reuse staged build; `--stop` to stop daemon) |
| **Headless screenshot of an app or shell view** (fast, no compositor/GPU) | `cargo app shot notes --viewport 1280x800` / `cargo app shot shell --scenario "the default shell"` |
| **Drive an app via actions/resources → headless screenshot** | `tools/dev/headless.sh up --apps notes` → `tools/dev/headless.sh do ...` → `tools/dev/headless.sh theme light` → `tools/dev/headless.sh shot out.png --window notes` |
| **Open a live shell view headlessly** (seeded apps, `tilo` actions, screenshots) | `cargo shell` (`--ready /tmp/shell.json` for scripts; `--size WxH --scale S`) |

Four layers, each useful on its own:

1. **`tilo-session --backend headless`** — the real session binary, painting into an off-screen texture instead of a display, publishing the same sockets and files a login session does.
2. **`tilo-control` / `TILO_TEST_CONTROL`** — JSON over a unix socket: click, drag, type, invoke an action, snapshot, read the layout.
3. **`scripts/headless-examples/`** — short Python harnesses that spawn a session, drive it and put it down.
4. **`tilolang dev` and `scripts/agent-loop/session.py`** — an app rebuilt on every source change, in a session of its own.

The session binary is `tilo-session` (`crates/desktop/session`); its scenarios are `crates/desktop/session/tests/`.

## Check the shell before starting a desktop

Run `t test shell-questions` while changing approval prompts or the folder
chooser. It renders the shell in process, feeds it workspace and
window updates through a test session link, and checks what people can see
and press. It skips building the separate launcher, daemon and CLI.

For permission changes, follow with `t test ask-banner-shots` to exercise
the daemon and launcher on desktop and phone layouts in light and dark
themes. To check a single interaction at both sizes, pass its full test name.

```sh
t test ask-banner-shots --test ask_banner::an_answer_pressed_by_what_it_does_is_never_another_of_its_name
```

An installed image still needs its own boot and sign-in check.

## What a session publishes

A session binds its Wayland socket, its service sockets and its files under `$XDG_RUNTIME_DIR/tilo-session/`:

| Path | Written by | Read by |
|---|---|---|
| `wayland-display` | the compositor, when it binds its socket (`Compositor::listen`) | everything that starts a program beside the session: `tilolang dev`, `scripts/agent-loop/session.py`, `real_apps.ScriptedSession` |
| `workspace-id` | the session, on every workspace switch | `tilolang dev`, which names it to the session's file chooser with the app; `scripts/agent-loop/session.py`, which waits for it |
| `agent.sock` | the session's agent socket, for a session that reaches its device's daemon: each program the person says yes to is served MCP by the daemon | `tilo-runtime --connect` |
| `test-control.sock` | a development build, or `--test-control PATH` | `tilo-control`, every harness here |
| `admin-control.sock` | a session that owns the machine, for the device's owner | `tilo-control --socket …` (semantic ops only) |
| `headless-owner-control.sock` | a headless session started with `--headless-owner-control` | the same, for an owner's scripts |

`wayland-display` and `workspace-id` belong to the session the login's programs reach: a second session in the same runtime directory (a nested one beside a live desktop) publishes neither, and is reached through the socket name it printed on stdout. The display file, the workspace file and the sockets go when the session does.

The session prints what it bound, so a harness reads the answer rather than guessing a path:

```
WAYLAND_DISPLAY=wayland-1
TILO_MCP_SERVER=/run/user/1000/tilo-session/agent.sock
TILO_TEST_CONTROL=/run/user/1000/tilo-session/test-control.sock
TILO_ADMIN_CONTROL=/run/user/1000/tilo-session/admin-control.sock
```

A session that runs as a real login — its environment already names the Tilo desktop — also exports `WAYLAND_DISPLAY`, `XDG_CURRENT_DESKTOP=tilo:GNOME`, `XDG_SESSION_DESKTOP=tilo` and `XDG_SESSION_TYPE=wayland` to the systemd user manager and D-Bus activation, so a service those start finds the display (`crates/desktop/session/src/env.rs`). A nested session exports nothing, and a harness beside a live desktop clears `XDG_CURRENT_DESKTOP` before starting one (`real_apps.ScriptedSession` does), so a test session never repoints that desktop's user manager at its own socket.

## A session that owns no machine

A session started beside a live desktop must also leave the machine's own services alone: the VPN kill switch's root helper, `NetworkManager`, `BlueZ`, logind and UPower, and the system bus the desktop's daemons answer on. `TILO_MACHINE=hosted` is where that is declared, once, for the whole tree (`crates/platform/tilo-paths/src/machine.rs`): every service that acts on the machine reads it, so the session builds no client for those daemons and follows none of them. `dist/dev/nested-session.sh` sets it; a harness that starts its own session beside a live desktop sets it too, and every process the session starts inherits it. The same wrapper names the desktop the window lives in (`TILO_HOSTED_AT`, this computer's host name unless a caller names another), which the session's bar says beside the workspace ("Hosted at …"): a person looking at a session that is somebody else's window is told whose machine it runs on, and the words are its name, never an id.

Its desktop services serve on the session bus it was started on, as a login's do, and its apps reach that bus too. `dist/dev/nested-session.sh` starts it on a private `dbus-daemon` (`dist/dev/session-bus.sh`), so the desktop's own session bus keeps its portal and notification names.

The development sessions start the way a device's does. `dist/dev/nested-session.sh` and `dist/dev/shell-run.sh` start this computer's device daemon (`tilo-runtime`) first, in the session's environment, as the person's own service starts it (`dist/dev/device-daemon.sh`). A fresh state founds its person through it (`devices#found`). The session then finds the daemon running and asks it to start the shell (`shells#start`), so the shell gets the link it reaches the daemon's workspaces on. The daemon and the shell write to the session's log. A session started in a window of another desktop sends that window's connection with its start, as a descriptor on the `shells#start` call: the daemon starts the shell with the connection and with a link of the shell's own, so a nested session reaches the daemon's workspaces too. The link's secret admits one connection; a second one naming it is refused.

A session that says nothing owns the machine it was started on, which is what a login is; only a session that must keep away from the machine has to say so. A headless session a script starts without it is treated as owning the machine, and would reach the host's daemons — which is why every example here sets it beside a live desktop.

## Layer 1: a session with no display

The same binary and the same code paths as a login; the backend paints into a wgpu off-screen texture. Nothing appears on your desktop, and no `DISPLAY` or `WAYLAND_DISPLAY` is needed.

```bash
# A session of its own: a scratch home, XDG tree, runtime directory, identity
# and the socket it answers on (the tree's apps too, if you want them).
python3 scripts/headless-examples/real_apps.py --start --keep --state ~/tilo-headless
# prints {control, runtime, state, pid} once the desktop answers, and how to
# drive it:  target/nested-session/bin/tilo-control --socket <control> windows
# stop it with: kill -TERM -<pid>
```

`cargo headless` is the same session from the tree's own build, printing the socket and the exact command to drive it; `--ready FILE` writes the same JSON for a script. Either way the session's runtime directory comes from `dist/dev/nested-session.sh --print-runtime`, so the rule that picks a short private one lives in one place.

A harness whose subject is a build of its own — a release session a performance job compiled, a demo of this tree's debug build — starts that binary through `real_apps.ScriptedSession`: a scratch profile, the same runtime rule, `TILO_TEST_CONTROL` pointed at its socket, and everything removed on stop. `full-loop.py` is the short example.

By hand, one session is three lines:

```bash
export TILO_TEST_CONTROL=$XDG_RUNTIME_DIR/tilo-session/test-control.sock
cursor=$(mktemp -d)          # never /tmp itself: the runtime directory is the session's
export XDG_RUNTIME_DIR=$cursor/run HOME=$cursor/home
mkdir -p "$XDG_RUNTIME_DIR"
target/debug/tilo-session --backend headless --test-control "$TILO_TEST_CONTROL" &
```

The session's own flags, as `tilo-session --help`'s header documents them: `--backend drm|headless|nested`, `--size WxH`, `--output [NAME=]WxH[@X,Y][:SCALE]` (repeatable, for a multi-output layout, each display at its own scale where it names one), `--scale S` or `--panel-mm WxH`, `--connector NAME`, `--session-bus ADDRESS`, `--system-bus ADDRESS`, `--no-x11`, `--test-control PATH`, `--admin-control PATH`, `--headless-owner-control`, `--seed-apps`, and `-- COMMAND…` to run a program under it (the session then lives as long as that command).

`--test-control` and `--seed-apps` are honoured by development builds only; a release build serves the control socket only when built with `--features dev-overrides`, which the dev image's session carries. Every harness here is a development build, and says so when it is not.

Headless lays frames out and answers clients' frame callbacks but does not rasterize them: nobody is looking. `{"op":"snapshot"}` renders on demand. A viewer that streams frames attaches with `{"op":"watch","watching":true}` (`tilo-control watch on`).

A headless session owns no seat. It starts no power service: no lid or power-key delegation, no suspend on idle, and neither offers nor admits Suspend, Restart or Shut down from the power menu, the palette or `session.*` actions. Lock stays, because it locks the session's own scene. Test idle suspend through `SessionManager` and `TILO_IDLE_SUSPEND_SECS`, which drive the state machine without an actuator.

### Put `TMPDIR` somewhere with room

`/tmp` is a tmpfs shared with everything else on the box, and a few concurrent `rustc` processes fill it. When they do, anything that asks for a temporary file fails — harnesses here allocate session roots through `tempfile` — and the error surfaces from inside that call as `Quota exceeded`, a bare exit 1, or empty output. It reads like a bug in whatever you were testing, which is the expensive part. Point it at real disk before a run that spawns sessions:

```bash
TMPDIR=$HOME/tmp scripts/headless-examples/full-loop.py
```

Keep session roots short (`/tmp/qs-xxxx`-shaped): a unix socket path has a hard ~108-byte limit, and a deep temporary directory silently pushes the control socket past it.

### Owner control with an existing identity

For semantic actions on an existing owner's headless session, start
`tilo-session --backend headless --headless-owner-control`. The normal
first-login, device-owner, administrator-group, lock and caller checks apply, and
no development control variable is needed. The endpoint is
`$XDG_RUNTIME_DIR/tilo-session/headless-owner-control.sock`, separate from the
device's `admin-control.sock`; an existing live listener is never replaced.

That socket serves the semantic half of the protocol only — action frames
(listing, invoking and following actions), `state-dump`, `windows`,
`record-read`, the profile ops — and never synthetic input, snapshots or the test
identity. `tilo action list` and `tilo do` speak those frames:

```bash
TILO_TEST_CONTROL="$XDG_RUNTIME_DIR/tilo-session/headless-owner-control.sock" tilo action list
```

A locked session still requires its normal unlock action, and physical cursor and display acceptance stay a real-seat test.

## Layer 2: `TILO_TEST_CONTROL` — drive a running session

Best for ad-hoc interactive testing from a script or an agent, exploratory "click here, snapshot that" flows, and integration tests that assert against the live session.

### Enable the socket

```bash
export TILO_TEST_CONTROL=$XDG_RUNTIME_DIR/tilo-session/test-control.sock
target/debug/tilo-session --backend headless --test-control "$TILO_TEST_CONTROL" &
ls -la "$TILO_TEST_CONTROL"        # bound once it is there
```

The socket is 0600 in a 0700 directory the session creates. The session opens one only where `--test-control PATH` names it, which is how a harness says it started the session for tests; `TILO_TEST_CONTROL` is what the tools here read, and the session itself ignores it.

### `tilo-control`

```bash
cargo build -p tilo-control          # lands in target/debug; images ship /usr/bin/tilo-control
alias qc='cargo run -q --bin tilo-control --'

tilo action list calculator                  # what the desktop offers, without opening the palette
tilo open calculator                         # open an app; tilo do NAME does any action
qc list-targets                              # NAME (X, Y, W, H) per line
qc click add_workspace                       # click_named
qc click-at 400 300                          # click_at
qc drag 100 100 300 200 12                   # drag with 12 motion steps
qc key Enter                                 # a named key OR one character
qc type "hello"                              # one press+release per character
qc modifiers ctrl,shift                      # comma-separated set; empty clears all
qc snapshot /tmp/state.png                   # PNG to disk
qc windows                                   # open windows: workspace/strip, group, tab, app
qc state-dump --pretty                       # the live layout + chrome as JSON, without history
qc state-dump --history                      # … with effect receipts and audit trails
qc watch on                                  # stream frames, for a headless session drawing nothing
qc raw '{"op":"list_targets"}'               # escape hatch for unwrapped commands
```

Default socket: `$TILO_TEST_CONTROL`, else `$XDG_RUNTIME_DIR/tilo-session/test-control.sock` (an error, not a `/tmp` fallback, when `XDG_RUNTIME_DIR` is unset). Override with `--socket /path`. Errors surface as a non-zero exit and a structured `code: message` on stderr.

### Wire protocol

Newline-delimited JSON; every command answers one line.

```bash
# List every clickable widget by name + rect:
echo '{"op":"list_targets"}' | nc -U "$TILO_TEST_CONTROL"

# Click a widget by name (resolved from the live widget tree):
echo '{"op":"click_named","name":"add_workspace"}' | nc -U "$TILO_TEST_CONTROL"

# Click at raw coordinates:
echo '{"op":"click_at","x":400,"y":300}' | nc -U "$TILO_TEST_CONTROL"

# Drag from one point to another (default 8 intermediate motions):
echo '{"op":"drag","x_from":100,"y_from":100,"x_to":300,"y_to":200,"steps":12}' | nc -U "$TILO_TEST_CONTROL"

# Set modifiers, send a key, clear them:
echo '{"op":"modifiers","ctrl":true,"shift":false,"alt":false,"logo":false}' | nc -U "$TILO_TEST_CONTROL"
echo '{"op":"key","key":"k"}' | nc -U "$TILO_TEST_CONTROL"    # Ctrl+K opens the palette
echo '{"op":"key_down","key":"a"}' | nc -U "$TILO_TEST_CONTROL"
echo '{"op":"key_up","key":"a"}' | nc -U "$TILO_TEST_CONTROL"
echo '{"op":"modifiers","ctrl":false,"shift":false,"alt":false,"logo":false}' | nc -U "$TILO_TEST_CONTROL"

# Type a string (one press+release per character):
echo '{"op":"type","text":"hello"}' | nc -U "$TILO_TEST_CONTROL"

# Wheel and touchpad motion, as a device would send it (a notch up is a
# positive `dy`), and the touch gestures a session's seat understands:
echo '{"op":"scroll","dx":0,"dy":-30}' | nc -U "$TILO_TEST_CONTROL"
echo '{"op":"swipe","fingers":3,"dx":0,"dy":-300}' | nc -U "$TILO_TEST_CONTROL"
echo '{"op":"pinch","fingers":2,"scale":1.25}' | nc -U "$TILO_TEST_CONTROL"

# Capture a PNG of the current state:
echo '{"op":"snapshot","path":"/tmp/state.png"}' | nc -U "$TILO_TEST_CONTROL"

# The live layout + chrome as JSON. A workspace's append-only history (effect
# receipts, task audit trails) is left out; add "include_history":true to get
# it. `peers` is who is here: this session's own row, and one row per
# workspace it takes part in with everyone present there, as the roster every
# surface draws is read.
echo '{"op":"state_dump"}' | nc -U "$TILO_TEST_CONTROL"

# Just the open windows, one row per tab:
echo '{"op":"windows"}' | nc -U "$TILO_TEST_CONTROL"

# Pointer press and release as separate events. `click_at` bundles them,
# which cannot express a drag-and-drop: the source client has to be *holding*
# the button when it calls start_drag, and the drop happens on a release that
# arrives after the pointer has travelled to another window.
echo '{"op":"pointer_move","x":260,"y":140}' | nc -U "$TILO_TEST_CONTROL"
echo '{"op":"pointer_button","pressed":true}' | nc -U "$TILO_TEST_CONTROL"
echo '{"op":"pointer_button","pressed":false}' | nc -U "$TILO_TEST_CONTROL"

# Actions by name, no coordinates, through the same resolution, availability,
# confirmation and argument binding the live host applies: `tilo` sends the
# action model's frames (`RemoteActionFrame`) to the same socket.
TILO_TEST_CONTROL=... tilo action list notes
TILO_TEST_CONTROL=... tilo do new-note --title Trip

# Records an app publishes, read through the record API as this person reads
# them, answered once they differ from `after` (the `revision` an earlier answer
# gave) or `wait_ms` passes:
echo '{"op":"record_read","app":"notes","records":["notebook"]}' | nc -U "$TILO_TEST_CONTROL"

# The compositor's own memory report (see "Idle memory"):
echo '{"op":"process_memory"}' | nc -U "$TILO_TEST_CONTROL"

# Mint the throwaway identity a development login opens its layout with:
echo '{"op":"provision_test_identity"}' | nc -U "$TILO_TEST_CONTROL"
```

The full set is `Op::ALL` in `crates/desktop/session/src/test_control.rs`, where the
`Op` enum and its comments are the source of truth.

### Response shapes

```
Successful query (list_targets):
  {"targets":[{"name":"add_workspace","rect":[1234,56,32,32]}, ...]}

Successful action (click_*, drag, key, type, modifiers, snapshot,
                   pointer_*, scroll, swipe, pinch):
  {"ok":{"frame":0}}

Error:
  {"error":{"code":"unknown_target","message":"no addressable widget named ..."}}
```

Error codes: `parse_error` (malformed JSON or unknown command), `unknown_target`, `unavailable`, `unknown_action`, `unreadable`, `input_failed`, `stale_cursor`, `identity_exists`, `dev_image_only`, `provision_failed`.

A press is proven ready for the target it names and the widgets that target sits in, never for the desktop at large: a widget elsewhere asking for frames for its own reasons does not hold an unrelated target back. The desktop as a whole must still be settled — setup closed, no workspace, strip or window-group switch underway — because a rectangle read then is one the caller never saw.

### Widget targets — how `click_named` finds things

Every widget in the tree exposes a name through either:

- `Widget::test_id()` (opt-in): a stable name, e.g. `command_palette_input`, `strip_switcher`;
- a path fallback: `Parent/Child[index]`, e.g. `OverlayHost/TopBarChrome/Button[0]`.

`list_targets` returns every widget with a non-zero rect. The bare path is registered when there is exactly one sibling of that name; the indexed form always works. To make a widget addressable, override `Widget::test_id()` in `ui` to return `Some("my_stable_name")` — see `command_palette_input` in `crates/ui/ui-app/src/action_palette.rs`.

`says` answers whether the shell shows a text now, as a screen reader reads it (`{"op":"says","text":"Live now"}` → `{"answer": {"says": true}}`): a label, description or value of any part on screen. A tilolang shell's controls are named by their paths, which never carry the words it shows.

#### Naming a control by what it does

A hosted window's composition moves a control — an app's "new note" stands in the bar of a window with nothing yet and in the columns' header once it has something — and the person's language renames it, so a name or a coordinate found once finds nothing after. What the control does does not move. A control that runs an app action, and a field that edits a record, publish it:

- the record kind it acts on, then the operation, in the app's own ids, joined by `\x1f` (`U+001F`): `tl.so.tilo.notes.Notebook\x1fqymo5lg2` for a notebook's `new_note` (`qymo5lg2` is the id `apps/tl/notes/app.ids` gives that declaration), or `mavvhka7\x1folsyp3aw` for a note's `body` field;
- in the accessibility tree, as the node's author id (`AccessNode::action`, AT-SPI's `accessible id`), and in `list_targets`, as `identity`;
- `click_named` takes that `identity` instead of a `name`, and presses the control wherever the window draws it; an invocation that names the same kind and operation at the app's action API runs the same action, so a tool that read a control can also call what it does.

Read the ids the app publishes (`apps/tl/<app>/app.ids`) rather than its words; `scripts/headless-examples/tilolang-e2e.py` builds them with `doing(app, type, action)`, naming the app holding the records when the action is another app's (`doing("today", "Tasks", "morning_cleanup", on="tasks")`).

## Layer 3: the example harnesses

`scripts/headless-examples/` holds short, stdlib-only scripts. Read them as templates; copy them into your own automation.

```bash
./scripts/headless-examples/full-loop.py
# spawns a session, opens the palette, types "Files", writes two PNGs and
# tears the session down.
```

- `real_apps.py` — the one client: `Session` (the tree's apps), `ScriptedSession` (a build of its own), `Agent` (the MCP server), `Session.attach` (a session another tool started)
- `reaper.py` — takes a session down, process group and all
- `list-targets.py`, `click-and-snapshot.py`, `keyboard-flow.py`, `drag-demo.py`, `full-loop.py` — one op each
- `first-frame.py`, `startup-frame-timeline.py` — what a session's first frame costs
- `session-e2e.py`, `canvas-e2e.py`, `files-clipboard-e2e.py` — whole flows, each on a session of its own
- `tilolang-e2e.py`, `hosted-names-proof.py`, `agent-sessions-proof.py`, `session-lock-proof.py` — the proofs `tools/ci/session-proofs.sh` runs, as the t checks `e2e/tilolang`, `e2e/two-people`, `e2e/agent-sessions` and `e2e/session-lock`
- `notes-persist-proof.py`, `notes-caret-proof.py`, `shell-restore-proof.py`, `audio-absent-proof.py` — proofs that need the tree's apps built (the restore proof checks that a session comes back to the layout it had)
- `app-walk.py` — the first-hour walks: the shell and each app, walked in every version still in the tree (the Rust shell and the tilolang one, a Rust app and its port) and held to main's baseline; `scripts/headless-examples/walk.sh WALK` is the one command (`scripts/headless-examples/README.md`, "First-hour walks")

`scripts/headless-examples/README.md` says what each proof asserts.

### Select search results by identity

Use `tilo action list QUERY` (or a catalogue frame, as `real_apps.catalogue` sends one) to inspect the same providers the palette uses. Enumeration starts asynchronous index refreshes; a cold query can be incomplete. Retry within a bounded deadline when the expected app is missing, and report it as unavailable if the deadline expires. Opening the palette is unnecessary.

Titles are display text, not identities. Two results can both say "Open Calculator":

| Provider | ID | Meaning |
|---|---|---|
| `applications` | `dev.tilo.calculator` | Native Tilo Calculator |
| `applications` | `org.gnome.Calculator` | Host GNOME Calculator |

Inspect `kind`, `subtitle` and the `(provider, id)` pair before choosing, keep the pair, and invoke that target; never substitute the first same-named result when the intended app is absent. `score` ranks results but does not establish identity.

After launch, enumerate again and inspect the app actions' `application`, `resource`, `operation`, `params` and `contract` fields. Invoke the returned target with its declared arguments, with a `wait_ms` so the answer is the result and not the admission. To follow a pending receipt, observe its invocation with a `wait_ms`, never a sleep-and-retry loop. Then read back the affected resource or the session's state to verify the effect. A descriptor alone does not prove execution, and a visible tile alone does not prove the app has rendered. A packaged app is up when a process of it runs from the session's store — `/var/tilo-apps/<application id>/`, the only place its binary sits inside the sandbox — and the session holds its window (`windows`); what it draws is proved by a control it offers (`list-targets`) pressed, and what that changes. `real_apps.Session.answering` waits for the first two and leaves the last to the check.

## A session with the tree's own apps

The recipes above start the session alone: it lists no applications, so a click on Tasks finds nothing to start. Showing a real app's window with real content needs a session that has the apps *installed* and starts them through `tilo-launcher` and its sandbox, as an image does. One harness does that, `scripts/headless-examples/real_apps.py`; the checks that drive apps (`tilolang-e2e.py`, `canvas-e2e.py`) are built on it.

```bash
# Once per tree: the session's programs, the apps, and the runtime they link.
# Through a remote-exec prefix when this machine has no toolchain for it:
export TILO_NESTED_SESSION_BUILD_EXEC="…"   # optional
python3 scripts/headless-examples/real_apps.py --start --build --open notes --shot /tmp/notes.png

# Afterwards every start reuses that build (seconds) and installs nothing twice:
python3 scripts/headless-examples/real_apps.py --start --open notes --shot /tmp/notes.png
python3 scripts/headless-examples/real_apps.py --start --open file-explorer --open chat --keep
```

The build takes the app list from `TILO_NESTED_APPS`. Through a remote-exec prefix, pass it in the program's own environment — `<prefix> env TILO_NESTED_APPS="notes …" dist/dev/nested-session-build.sh`, which is what the harness does — because a builder runs with its environment, not this machine's.

`--start` starts `dist/dev/nested-session.sh` headless on lavapipe alone (`--software`: it never opens this machine's GPU) on a private runtime directory and a throwaway identity. The session also starts its own surfaces — the lock screen, the quick settings panel and the on-screen keyboard, beside its executable — and its own sound server: `pipewire`, `pipewire-pulse`, `wireplumber` and `pw-cli` must be on `PATH`, and it refuses to start without them rather than start as half a desktop. That sound is the session's own: its WirePlumber runs without the audio and Bluetooth monitors, so the only output is the session's null sink and the machine's cards and Bluetooth stay the host's. The apps it installs are `--apps` (default: Files, Chat, Settings, Terminal), signed with the session's own key and installed through `app` into the session's store — the same path the image's `/usr/share/tilo-apps` is built through. `--open APP` launches it through the workspace's own open of it (`app.so.tilo.<app>#open`) and waits until a process of it runs from the session's store with its window in the layout; `--shot` writes a PNG of the whole desktop. `--keep` leaves the session running and prints its ready JSON — the control socket, the runtime directory and the state directory — so `tilo-control` drives it from anywhere:

```bash
TILO_TEST_CONTROL=<control from the ready line> <build>/bin/tilo-control windows
kill -TERM -<pid>   # the session's own process group: its apps, services and bus too
```

Never start an app binary by hand and never run `tilo-launcher` outside a session: an app launched that way has no window to show (`no runtime host found`), and the launcher refuses one that is not in a session's scope. From Python, mount the same harness instead of a second one:

```python
from real_apps import Session, prepare

prepare(state, apps="notes", built=False)          # idempotent
with Session(state) as session:                    # fresh desktop, headless
    session.start()
    session.launch("notes")                        # through the launcher
    session.answering("notes")                     # its process runs, its window is in the layout
    session.snapshot(out / "notes.png")
```

`session.click_named(name)` presses an app's own control, `session.wait_target(name)` waits for one to be laid out, `session.windows()` reads the layout, `session.type(text)` and `session.key(...)` type, `session.actions()` and `session.invoke(provider, id)` read and invoke what the apps publish. There is no `foreign_frames` op and `list_targets` names dedupe across surfaces, so readiness is the process plus the window, never a frame op.

## An app under development: `tilolang dev`

`tilolang dev APP_DIR` builds an app, runs it in the session beside it and restarts it on every source change, so an agent (or a person) can drive the app it is writing. It draws on the display from `wayland-display` and reads the workspace in front from `workspace-id`, which it names to the app and to the session's file chooser; a window it opens lands in that workspace, as the session places any window that arrives without a launcher naming one.

`scripts/agent-loop/session.py` wraps that for an agent: `start` puts a headless session and a `tilolang dev` on a private home, runtime profile and identity; `mcp` is the MCP endpoint for that session on stdio; `usage` and `report` say what each connection cost and what the agent made, from the app's own `history`, `inspect` and `look` actions.

```bash
scripts/agent-loop/session.py start apps/canvas
scripts/agent-loop/session.py mcp canvas     # in the model harness's MCP config
scripts/agent-loop/session.py usage canvas --calls
scripts/agent-loop/session.py stop canvas
```

The agent's only way in is the ordinary one: `tilo-runtime` over the app's published actions, and the app's window as a person uses it. Everything lives under `target/agent-loop/APP` (state, logs) and a private directory in `$XDG_RUNTIME_DIR`; the real home, settings, identity and workspaces are never read or written.

## Per-app screenshots and drives

Apps built on the shared `ui` toolkit accept `--shots PATH` (and an optional `--viewport WIDTHxHEIGHT`) and write a PNG without opening a window:

```bash
./target/debug/notes --shots /tmp/notes.png
./target/debug/file-explorer --shots /tmp/files.png
```

They run a single `sync → build_layout → compute_layout → apply_layout → draw` cycle through `ui::offscreen` — no event loop.

`--shots` renders one cold-start frame and delivers no input, so it cannot answer "does what the user did survive a restart?". Every `ui` app also accepts `--headless-drive '<json>'`, which stands the real widget tree up over a real Taffy tree and feeds it the same `WindowEvent` values winit would, through the same `Widget::handle_event` a live click goes through — no window, no GPU.

```bash
# What can I address? (test_id, else the Parent/Child[index] path fallback)
./target/debug/notes --headless-drive '{"targets":"/tmp/targets.json"}'

# Click two of them, then write the app's document out as JSON.
./target/debug/notes --headless-drive '{
  "actions":[{"click_named":"Toolbar/Button[1]"},{"type":"cpu"}],
  "dump":"/tmp/after.json"}'
```

Steps: `click_named`, `click_at` (`[x, y]`), `tap_named`, `tap_at`, `swipe_at`, `key`, `type`, `modifiers`, `perform` (an accessibility verb on a named target: `activate`, `set_value`, `expand`, …), `press` (one control, by what a person finds it by), `search` (the system's search, scoped to the app), `invoke`, `wait_for_named`, `expect`. Options: `viewport` (`[w, h]`), `dump`, `targets`, `results`, `capture`, `window_bar`, `scenario`, `resources`, `workspace` (run over the workspace the device serves, so a call reaches another app). The whole grammar is `crates/platform/headless-schema/src/lib.rs`. Exit codes: `0` all steps ran, `1` a step failed (the reason is on stderr — a missing target is an error, not a silent no-op), `3` persistence was unavailable.

`invoke` performs one action the app publishes, by address, through the same resolution, availability, confirmation and strict argument binding the live host applies:

```json
{"invoke": {"resource": "notes.notebook", "action": "new-note", "args": {"title": "Trip"}}}
{"invoke": {"resource": "installer", "action": "next", "expect_error": "action_unavailable"}}
```

`confirm: true` satisfies a `Confirm` contract and `confirmation_phrase` a `Phrase` one; `expect_error` makes the step pass only when the API refuses with that code, so a scenario can prove a refusal as well as a success. `results` retains what each `invoke` returned, in order, within the limits documented in `crates/ui/ui-app/src/app/driver/jobs.rs`. `bind` keeps an answer for later steps as `{{name.path}}`.

An argument that takes a resource names it by its published address, which the step answers with the reference the action's parameter asks for (the app, kind, id and label this window publishes it under):

```json
{"invoke": {"resource": "tl:so.tilo.calendar:root-53uahg6d", "action": "new_task", "args": {"title": "Book the room", "p": {"resource": "tl:so.tilo.calendar:root-53uahg6d/i01a21"}}}}
```

The address is the one `bind` hands back (`{{project.resources.0}}`), so a plan writes no identity it cannot know: a development build's app id is the run's.

`press` presses one control, as a person's pointer and an assistive technology press it, by the address a walk uses: the name the control answers to (or a list row's title), what it does (`identity`, the stable identity an action's control carries), or the published address of the resource a row presents:

```json
{"press": "Bookmarks"}
{"press": {"name": "Presenter"}}
{"press": {"resource": "{{document.resources.0}}"}}
{"press": {"name": "Tag…", "verb": "show-context-menu"}}
```

A row pressed this way opens its own item, and a button runs what its press runs: a control a plan could only name by a widget id before.

`search` opens the system's search scoped to the app with its query typed, as the app's search button or the window's search does — the app's own records found, never a private field of the app's:

```json
{"search": "deploy"}
```

The same driver runs in Rust: `tilo_app::framework::testing::drive_live_window` mounts an app's real window in a test and feeds it input. `TestEnv` (`tilo_test_env`) is the machine around it: a home in a temporary directory, a clock fixed at `CAPTURE_LOCAL_TIME`, a network closed to external hosts until `allow_external`, and `with_files` for fixtures.

Assert on the record, not the widget: the body the store holds, the history entry's author, the undo that reaches the starting state. A test that reads internal fields of the widget proves nothing a user, a script or an agent can observe.

`Driver::invoke_action` is the same call from Rust, and `Driver::deliver_external` delivers a `UserEvent::External` payload the way the live host does. `apps/imager/src/setup/destination/installer_app/host_journeys_tests.rs` runs the installer's journeys this way, through the host API, against a recording install backend, a Wi-Fi backend and an account fixture.

## Layout checks on the build servers

`tilo-layout-check` lays every view of the tilolang apps (`apps/tl`) out headlessly at window
sizes from 320x568 to 3440x1440, at display and text scales, and reports overflow, clipped text,
overlaps, hit targets below the minimum, pages that scroll sideways and the rest of
`docs/designs/app-language/layout.md`, each at the view's node in the source. It takes the
machine for a whole pass, so it is a t check and never runs on a workstation:

```bash
t test layout-check                    # every scenario of every app, each its own check
```

Every scenario is a check of its own, named `layout-check/<app>/<scenario>`: the entries
`tools/layout-check/scenarios.toml` lists, which `tools/layout-check/scenarios.py` writes from
the `scenario "..."` declarations the apps make. A check's run reads that scenario's file, its
app's package and the shared toolkit, and no other scenario of the app. The checks run side by
side, so the shell's 124 finish in about ten minutes where the one pass took an hour, and an
unchanged run comes back from the cache. A change under `apps/tl` still moves every check's key
today — the tool's run reads only its own scenario and its build is cached across such an edit, so
the extra dependency is in t's key — and an app's checks then rerun in parallel. The sizes are
320x568 and 390x844 (a phone's) and 1280x800 (a laptop's), and each keeps its own frames and shots.
The tool itself is built once per architecture, by the `layout-check-tool-<arch>` checks every
scenario's check and the report need, so no scenario's job compiles anything; a node runs the one
its architecture can exec, and the layout is the same on both.

A check of one scenario says what it found and passes: its report is an input to
`layout-check/report`, which is the verdict. The report reads every scenario's report, lays out
the views no scenario showed once, and fails on a finding the allow-list
(`tools/layout-check/tests/layout_check/allowed`) does not name, on an allow-list line no longer
named and on a view no scenario reaches, reporting the whole tree as one pass used to.

```bash
t test layout-check/shell/an-afternoon-of-work   # one scenario
t test 'layout-check/shell/*'                    # one app's scenarios (quoted: t expands the glob)
t test layout-check                              # every app, and the report over them
t log layout-check/shell/an-afternoon-of-work    # one check's log
```

For a quick visual review, use the same scenario name without the
`layout-check/` prefix. The preview uses the x86-64 renderer alone, so it can
finish while the ARM worker builds images. It saves light and dark captures
at 320×568 by default. It renders one size and follows only the actions you
request. To reproduce a report from a specific window, pass its logical size
and text scale, for example `--input size=1050x760 --input text_scale=1.25`.
Widths up to 768 logical pixels use touch input. Add `--input locale=de-DE`
to check German text. Use the full scenario check for the standard matrix
and automatic interaction checks.

To inspect the editable setup question before sending it, run

```bash
run=$(t test --detach layout-preview --input scene=assistant/an-assistant-window \
  --input 'press=Help me set up Tilo' | head -n 1)
t outputs layout-preview --run "$run" --to /tmp/tilo-preview
```

Open the light and dark images under `/tmp/tilo-preview/target/layout-check/preview/320x568/`. Follow the
sequence from the first screen through each action. Check that the next step is clear,
the important wording fits and the controls are easy to reach. A clean report can still
hide a truncated instruction or a choice buried below the fold.

A scenario's check takes the whole-tree run's inputs, which are part of its key and show in its
result: `size` reports one size instead of all three (`--input size=390x844`), `shots=true`
writes the window at each reported size as a PNG, `press` presses a control by the words it
carries before each window is read, and `dump=true` prints every frame laid out rather than only
the frames a finding came from.

```bash
t test layout-check/tasks/a-busy-week --input size=390x844
t test layout-check/tasks/a-busy-week --input size=390x844 \
    --input press="Mark Buy oat milk and eggs done"
t test layout-check/tasks/a-busy-week --input size=390x844 --input shots=true \
    --input press="Mark Buy oat milk and eggs done" --input dump=true
```

A key or a staged view state has no input yet: use the CLI's `--key` and `--state` flags over the
apps you are looking at.

A check keeps its outputs, which `t outputs` fetches:

```bash
t outputs layout-check/shell/an-afternoon-of-work --to ~/layout-shots
```

That writes `~/layout-shots/target/layout-check/shell/an-afternoon-of-work/`, which holds
`report.txt` (the report the check's log prints: every finding with its app, view, node and
source line, then the counts), `dump.txt` (the toolkit's inspection of the layouts a finding was
read from at each size: each widget's box, clip and semantics; `dump=true` writes every frame
instead) and `report.json` (the same report for `layout-check/report`, which merges the
scenarios'). A check that asked for the pictures (`shots=true`) also keeps one directory per size
holding one PNG per window per theme (`<app>-<view>-<theme>.png`, light and dark), as each
scenario leaves the window: rasterising every window is nine tenths of what a run costs, so the
verdict's run takes none. `t outputs` starts the run for this state if none ran, so the shot is
always of the code as it stands here; a run with inputs is fetched by its id, which
`t test --detach` prints:

```bash
t test layout-check/shell/an-afternoon-of-work --input shots=true --detach
t outputs layout-check/shell/an-afternoon-of-work --run <run> --to ~/layout-shots
```

`layout-check/report`'s own outputs hold the merged report (`report.txt`, `report.json` and
`dump.txt` of the views it opened).

## Screenshots of every app

`tools/screenshots/run.py` photographs every app of the default collection in realistic situations, set up only through each app's actions and the controls its window offers by name. A plan per app, `tools/screenshots/<app>.toml`, lists situations; each is a name, a one-line title and the steps that reach it (`invoke`, `press`, `search`, `wait_for_named`; no clicks or keys):

```toml
[[situation]]
name = "week-with-events"
title = "A calendar week with events"

[[situation.steps]]
invoke = { resource = "calendar.calendar", action = "new-event", args = { event = { title = "Design review", start = "${MON+1}T10:00", end = "${MON+1}T11:00" } } }

[[situation.steps]]
invoke = { resource = "calendar.calendar", action = "show-week" }
```

Dates are written relative to the day of the run (`${TODAY}`, `${TODAY+3}`, `${MON+2}`, this week's Wednesday), so a week or an agenda has content whenever the shots are taken. A resource an action takes as an argument is named by its address, which the step answers with the reference the action's parameter asks for: `args = { p = { resource = "{{project.resources.0}}" } }`. A control is pressed by the name a person reads it by, or by what it does: `press = "All slides"`, or `press = { identity = "discord-bridge-server" }`.

Every picture comes from a real headless Tilo session, started the way a login starts one (`scripts/headless-examples/real_apps.py`, the harness the app walks use): the app is installed as a signed package and opened through the session's launcher, and its situations are driven through the session's dispatch, which carries the person as the caller — so an author-only record is the person's, and a file an action made is the file its rows show. Each situation gets a session of its own, so no picture shows another situation's data. The theme is switched through the person's settings, and each picture is the app's own window, cropped from the session's frame where the shell drew it. A session starts at each viewport its pictures are taken at: wide (1280x800) and compact (420x800), and any its plan names (`sizes = ["large"]`, 2560x1440). An app without a plan is photographed as it opens.

A tilolang package of the collection is photographed the same way: its plan names one of the app's own scenarios (`scenario = "a week of notes"`), and the session seeds the app from it (`TILO_SEED_APPS` and `TILO_SEED_SCENARIO`), where a native app's plan reaches its situation through actions. The session build and the app's package come from `dist/dev/nested-session-build.sh`, as the app walks' checks take them.

Each app's directory (`<out>/<app>/`, pictures named `<situation>-<theme>-<size>.png`) holds `manifest.json` (its situations, titles and pictures), `resources.json` (the actions the app offers) and `inspect.json` (the window the first situation laid out, with what each control says to assistive technology); `summary.json` at the top lists every situation that failed, with the end of its log, and `<situation>.log` beside the pictures says why. With a session build at hand, the runner takes one app or all, on the software renderer; on a laptop take the GPU lock:

```bash
flock ~/TiloData/.gpu-lock tools/screenshots/run.py \
    --out target/app-screenshots --apps "tl-notes tl-calendar"
```

## Measuring the frame loop

The session carries per-tick instrumentation — cadence, per-phase durations, input-to-present latency — behind env vars, and a harness that drives a measured run:

```bash
# 8 s idle run on the headless backend; prints the frame-time distribution.
scripts/perf/frame-loop-bench.py --seconds 8

# Under load from a client that commits a new buffer every frame, with a
# click injected every 50 ms so latency is measured.
scripts/perf/frame-loop-bench.py --seconds 8 --load fullscreen --input-hz 20

# The nested-Wayland backend, inside a headless `cage` so no window appears
# on your desktop. The only local way to exercise the render thread — the
# headless backend deliberately presents inline.
scripts/perf/frame-loop-bench.py --seconds 8 --backend nested --nested

# Force a non-60 Hz cadence when no such panel is attached.
scripts/perf/frame-loop-bench.py --seconds 8 --refresh-hz 144

# Diff two runs, or re-read a recorded trace after changing the warmup.
scripts/perf/frame-loop-bench.py --compare before.stats.json after.stats.json
scripts/perf/frame-loop-bench.py --resummarize target/frame-bench/run.csv
```

| Env var | Effect |
|---|---|
| `TILO_FRAME_TRACE=/path.csv` | one row per loop tick |
| `TILO_FRAME_CPU_TRACE=/private/path.csv` | numeric companion for painted ticks: phase CPU and bracketed clock anchors |
| `TILO_FRAME_SUMMARY=/path.json` | percentile summary on clean exit |
| `TILO_FRAME_WARMUP_MS` | samples excluded from the summary (default 1500) |
| `TILO_RUN_SECONDS` | exit cleanly after N seconds, flushing both |
| `TILO_REFRESH_HZ` | force the presentation rate (diagnostic) |
| `TILO_PAINT_STATS=1` | 2-second painted-vs-idled counter on stderr |
| `TILO_PAINT_STATS=ticks` | the same, plus a `paint-tick: painted=… woke=…` line per iteration |
| `TILO_LOOP_TIMING=1` | log any tick over 100 ms with a phase breakdown |

`TILO_RUN_SECONDS` matters for a scripted run: the trace and summary are written by the normal exit path, so a `SIGKILL`ed session loses them.

For a source-matched fixture, opt into `TILO_FRAME_CPU_TRACE` through its supported launch configuration, with a new, separate file in the fixture owner's private directory; an existing file is refused instead of overwritten. Join the companion's `seq` and `start_us` to the original rows. It records no application payload, titles, paths or identities. The companion measures calling-thread and aggregate process CPU separately for layout, scene construction, submission and the layout-start-to-submit-return interval; process CPU includes parallel renderer and other background threads, so a low thread CPU value alone cannot identify GPU waiting, host scheduling or TCG overhead. `present_async=1` means submit timings cover enqueueing, not the render worker's completion. `anchor_unix_us` is bracketed by guest `CLOCK_MONOTONIC` readings; `anchor_offset_us` measures tick-start-to-`Instant` sampled inside that bracket. Unavailable CPU or monotonic clocks are blank, not zero.

### What an agent waits for

`scripts/perf/agent_rtt.py` times the control socket: a catalogue frame, `state dump`, a no-op invoke and throughput under concurrent clients. `--socket PATH` drives a running session; `--spawn SHELL` starts one through `real_apps.ScriptedSession` and removes it on exit.

## Idle wakeups and idle memory

An idle desktop should leave the CPU asleep and hold little memory.

`scripts/vm-acceptance/run.py` measures the installed desktop: an idle session's compositor, its apps and the shared workspace's broker and shovels are sampled from `/proc` over a window, and `idle.wakeups_per_s.{shell,shell_threads,tilo-ush.four_apps}` record context switches per second beside `idle.frames` and `idle.loop_ticks_per_s`, which say the loop parked and painted nothing. Its budgets are in the same file (`BUDGETS`).

Headless covers what headless runs. Services and out-of-process apps are held by per-thread probes in their own crates: `tilo_test_env::idle::{spawned_thread, assert_stays_asleep}` for one service thread of a unit test, `idle_wakeups(pid, settle, window)` for a process tree, and `sample_process` with `Wakeups::between` for a stretch the test drives itself. `Wakeups::blocking_per_second` counts only voluntary switches, one per wakeup, together with a CPU bound that catches a thread spinning without blocking; `assert_stays_asleep` counts the times the thread was scheduled in, not its context switches.

The session's memory is read from its own socket: `raw '{"op":"process_memory"}'` sums `mincore` over `/proc/self/maps` per kind of mapping (`heap_main`, `heap_arenas`, `thread_stacks`, `anon_other`, `gpu_memfd` for lavapipe's device memory, `fonts`, `binary`, `libraries`, …), with glibc's in-use and free bytes and the threads by name (`crates/desktop/compositor/src/memory_report.rs`). It is the one that works on Tilo's kernel, which has no smaps (`CONFIG_PROC_PAGE_MONITOR=n`), so vm-acceptance R01 records the same report. Where a test runs on a kernel with smaps, `/proc/<pid>/smaps` beside it gives RSS, PSS and private dirty pages per mapping.

### Correlating app startup attempts

The session's `tilo::launch_latency` events carry `launch_id` and `launch_generation`. The generation is a diagnostic timestamp fixed at that process's first launch observation; it changes on a session restart and is not a VM layer generation or an authority token. Group events by both fields, not by app name: several windows can launch the same app concurrently.

With `tilo::launch_latency=info` in the session's `RUST_LOG` filter, each attempt reports request, spawn, map, first presented frame or retirement with its elapsed time and whether it spawned or mapped. Retirement can be placement cleanup and does not establish a process failure. The always-recorded `app-spawn:` and `app-exit:` lines carry the same pair plus the launcher PID; `launch_id=None` means there was no staged window timing record. Flight-recorder replay time and a saved timeout card do not establish the timestamp or cause of a fresh failed launch. This telemetry records no document, workspace, credential or grant contents.

## Liveness: is the loop turning?

A dev-build session also binds `<control socket>.live`, answered on its own threads, so it still answers when the main loop is deadlocked — which the control socket cannot:

```bash
printf '{"op":"heartbeat","budget_ms":500}\n' | socat - UNIX-CONNECT:"$TILO_TEST_CONTROL.live"
# {"alive":{"ticks":812,"latency_ms":0.2}}  or  {"stalled":{"budget_ms":500,"threads":[...]}}
printf '{"op":"threads"}\n' | socat - UNIX-CONNECT:"$TILO_TEST_CONTROL.live"
```

A heartbeat asks the loop, through a calloop ping source, to acknowledge a wake. One it does not acknowledge within the budget is a stall, and the answer carries every thread's state and kernel wait channel; when the main thread is blocked it also carries the backtraces of the threads blocked in a system call. A main thread still working is not interrupted, and neither is a thread that is running, faulting in a page or inside the allocator, because a backtrace is captured by a signal handler that allocates.

Every build, release included, also runs the main-loop watchdog (`crates/platform/liveness/src/watchdog.rs`). It needs no client: a thread of its own notices a session thread that has slept without running once, outside the loop's wait, for longer than any wait it makes is bounded at (`LONGEST_BOUNDED_WAIT`, plus one sample), writes the same thread dump to stderr and the journal, and exits with status 70, which hands DRM master and the VT back and ends the session at the greeter. A loop that is working, starved of CPU, idle, stopped, under a debugger or in the kernel's uninterruptible sleep is never ended, nor one sampled across a suspend. `main_thread_reads` (`crates/desktop/session/tests/main_thread_reads.rs`) keeps the loop's own threads off paths that read the layout.

## Where to look in source

| What | Where |
|---|---|
| Session binary and its flags | `crates/desktop/session/src/main.rs` |
| What the session publishes | `crates/desktop/compositor/src/lib.rs` (`listen`), `crates/desktop/session/src/published_workspace.rs`, `crates/desktop/session/src/env.rs` |
| `TILO_TEST_CONTROL` protocol | `crates/desktop/session/src/test_control.rs` |
| `tilo-control` | `crates/desktop/control-cli/` |
| Liveness socket and watchdog | `crates/platform/liveness/src/` |
| Headless backend | `crates/desktop/compositor/src/backend/headless.rs` |
| Frame-loop metrics | `crates/desktop/frame-metrics/src/lib.rs` |
| Memory report | `crates/desktop/compositor/src/memory_report.rs` |
| App headless drive | `crates/ui/ui-app/src/app/driver/` |
| Offscreen renderer | `crates/ui/ui-base/src/offscreen.rs` |
| Example harnesses | `scripts/headless-examples/` |
