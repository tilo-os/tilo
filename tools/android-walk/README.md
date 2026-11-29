# Walking the phone

The walk runs the phone app on an Android emulator against a real Tilo server on this computer,
and follows what a person does with it: sign in with a ticket, make a note, dismiss the app and
get a notification with buttons, open what it names, and use the widget.

`host.rs` is the walk's host: it starts a person's server, installs Notes and Files into their
workspace, prints a ticket the emulator reaches (`10.0.2.2` is this computer's loopback), and then
answers the files in `$WALK_DIR`:

| file | what it does |
| --- | --- |
| `stop` | ends the host |
| `tell` | has the person told the file's words as a question with an Approve button |
| `tell-in` | the workspace to tell in (default: the one the phone joins) |
| `toldlog` | prints what the person was told to the host's log |
| `ticket`, `workspace` | written by the host for the walk to read |
| `host-files.txt` | the walk's workspace files, as the host's server sees them |

## Running a walk

```bash
tools/android-walk/emulator.sh image          # once: the emulator image, with the SDK in it
tools/android-walk/emulator.sh start          # boot it (KVM needed; SwiftShader draws)

# The APK, at the head of the tree the walk is of:
t test android-apk                            # writes /target/android-apk/tilo-phone-x86_64.apk
```

The host runs on the computer the emulator runs on, so that its `10.0.2.2` is this computer's
loopback. A test run on a build server runs there instead, where the emulator is not, so build
the host here and start it here:

```bash
# The host, in another terminal. It builds Notes and Files first, which takes a few minutes.
cargo build -p tilo-phone --test walk_host
mkdir -p .claude/scratch/walk
WALK_DIR=$PWD/.claude/scratch/walk WALK_TL_APPS=$PWD/apps/tl \
  target/debug/deps/walk_host-* --ignored --nocapture
```

Where the build ran on a server, the APK is on that server: run
`t exec --needs android-apk -- bash -lc 'cp /target/android-apk/*.apk .'` with
`--fetch target/android-apk` to bring it back.

When the host prints `READY` and writes `$WALK_DIR/ticket`, install and start the app:

```bash
tools/android-walk/emulator.sh install target/android-apk/tilo-phone-x86_64.apk
tools/android-walk/emulator.sh adb shell am start -n so.tilo.phone/so.tilo.android.TiloActivity
tools/android-walk/emulator.sh adb exec-out screencap -p > shot.png
tools/android-walk/emulator.sh log            # the app's own log lines
```

A push to the app while it is closed needs a UnifiedPush distributor on the emulator: install
one (ntfy from F-Droid) and keep it out of battery optimization
(`adb shell dumpsys deviceidle whitelist +io.heckel.ntfy`). With none, the app hears of nothing
once it is closed, and the notifications it shows while it runs still arrive.

The ticket goes into the app's field with `adb shell input text "$(cat $WALK_DIR/ticket)"`, a
press on Sign in follows, and the workspace's apps show. `emulator.sh adb` is plain `adb`
against the emulator for everything else: `input swipe`, `exec-out screencap`,
`shell cmd notification`, `shell dumpsys`.

What the walk's log says it saw matters more than a screenshot alone: the app logs to logcat
under `tilo`, including `APP-STARTUP` (the launch's steps) and every warning. Set
`adb shell setprop debug.tilo.log <filter>` to keep more of it.

Stop the app the way a person does, with a swipe from the recents screen or
`adb shell am force-stop` only when the walk needs a process that is not there (a force-stop
also blocks the app's broadcasts, which hides the very notifications a walk follows). Close the
emulator with `tools/android-walk/emulator.sh stop`.
