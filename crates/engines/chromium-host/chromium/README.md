# Native Chromium host

A CEF offscreen browser process for the Rust browser engine. CEF is downloaded
as a pinned, digest-verified binary SDK by `scripts/browser/build-host.py`;
ordinary Cargo builds do not build Chromium.

## Build

From the repository root:

```sh
python3 scripts/browser/build-host.py
```

Alternatively configure CMake with `CEF_ROOT` pointing to the extracted pinned
SDK, `TILO_BLOCKER_LIBRARY` pointing to the Rust blocker static library, and
`TILO_OUTPUT_DIR` to the desired runtime directory. C++20 and CMake 3.21+
are required. macOS uses the Apple command line tools; Linux needs a supported
CEF distribution and the system runtime dependencies listed in its README.

The default macOS executable is:

```
target/chromium/Browser Engine.app/Contents/MacOS/tilo-chromium-host
```

Linux produces `target/chromium/tilo-chromium-host` and adjacent CEF resources;
run the browser against it with `TILO_CHROMIUM_HOST` set to that path. On Tilo
OS the engine is the signed runtime bundle `tilo-runtime/2026.10.23-chromium`
(`ui::webview::chromium::runtime`): the image build runs
`build-host.py --sdk-archive … --runtime …` and signs the resulting tree, the
browser's manifest requires it (`optional-runtimes`), so it installs and
updates with the browser, and the launcher mounts it read-only into the
browser's sandbox and refuses to start the browser without it.
Linux requires Chromium sandbox support (user namespaces or the distribution's
correctly installed setuid sandbox). The host never disables the sandbox. The
primary process skips Chromium first-run UI because Tilo owns onboarding; this
also avoids an offscreen initialization stall on Linux.

Run with `--profile=/absolute/profile/directory`. Each concurrently running host
must use its own profile directory. The profile is canonicalized to avoid
macOS `/var` versus `/private/var` cache path mismatches.

Browser processes that use one profile therefore share one host. The first
process to open the profile holds `<profile>.lock`, starts the host and serves
`<profile>.sock` beside the profile directory; every later process connects
there and drives its own tabs through that host (see
`crates/engines/tilo-webview/src/chromium/shared.rs`). The owning process calls
`ui::webview::chromium::serve_shared_until_idle()` after its event loop exits,
so the host outlives every process still using it.

## IPC

stdin/stdout are a binary protocol, not a terminal. Each packet starts with a
little-endian u32 length including a one-byte kind. Kind 1 carries UTF-8 JSON;
kind 2 carries u32 width, u32 height, then exactly width × height × 4 BGRA bytes;
kind 3 is a frame of another tab, its u32 tab first. Kind 4 (with
`--tilo-frame-damage`) changes a tab's last frame: u32 tab, width, height and
rect count, then each rect's u32 x, y, width and height, then each rect's rows
of BGRA pixels in turn.
The limit is 64 MiB per packet, with dimensions 1–8192 and checked frame sizes.

Whole frames need not go down the pipe. Started with `--frame-memory-fd=N`, the
host maps the memory that descriptor names (`src/frame_memory.h`: a header page
of per-slot state words, then two 64 MiB slots), closes it before anything else
opens a descriptor, and copies each whole frame's BGRA pixels into a free slot.
It marks the slot ready and sends kind 5: u32 tab, width, height and slot.
Damage packets stay in the pipe: they are small. The
reader copies the pixels out and marks the slot free; while both slots are
being read the writer waits for one, still sending events. The app creates the
memory, a memfd sealed against resizing on Linux and an unlinked POSIX shared
memory object on macOS, and the host inherits it at spawn; a host without
the flag, or given a descriptor of any other size, pipes its frames. The size
may be rounded up to the system's page, as macOS reports a shared memory
object's on Apple silicon, whose 16 KiB page is larger than the header.

JSON commands use `op`; events use `event`. Supported operations are navigate,
back, forward, reload, stop, resize, focus, mouse_move, mouse_button, scroll,
key, ime_composition, ime_commit, ime_cancel, ime_finish, scripts,
filter_rules, clear_data, devtools, page, shutdown. `filter_rules` takes
`rules` text and `enabled`: a boolean replaces the toggle, while null preserves
the current toggle. Compilation failure retains the previous rules and reports
an error. The shared protocol specification is in the browser implementation
plan. Invalid packets or command fields and stdin EOF close the browser.
Diagnostics use stderr or the profile's `cef.log`. Resize dimensions, pointer
coordinates and wheel deltas are physical pixels; the host converts them to CEF
logical coordinates using `scale_factor`.

Native editing history advertises `native_edit_history: true` in each tab's
`ready` / `tab_ready` event. A host without this flag never receives the new
`edit_history` command. Its only fields are `op`, `tab` and `direction`, where
`direction` is exactly `undo` or `redo`; extra fields are rejected. It invokes
CEF's native focused-frame Undo/Redo, without JavaScript or simulated keys. The
retained WebView offers this through the system `LocalUndo` capability, so the
same Edit operation services keyboard, menu and automation requests. Command
queue admission is not a claim that a history entry existed or completed.

Each tab's `ready` / `tab_ready` event also advertises `document_size: true`.
Only then may a tab receive `document_size` with exactly `op`, `tab` and a
boolean `enabled`. While enabled, the host reads the page's layout metrics over
DevTools after each paint (one read in flight, one more after it when painted
meanwhile) and sends a `document_size` event with `width`, `height` (the
content size in CSS pixels, never less than the view) and `scroll_y` whenever
any changes. The page can neither observe nor answer it. An embedder sizing the
view to its content (Mail's reader) enables it; it is off by default.

`ready` also advertises `selection_text: true`: a tab may then receive
`selection_text` with exactly `op`, `tab` and a positive `request_id`, and the
host answers with a `selection_text` event carrying the same `request_id` and
the frame's selection as `text` (empty when nothing is selected, at most 1 MiB).
An offscreen engine cannot reach the system clipboard; the embedder copies it.

`ready` / `tab_ready` advertise `page_events: true`: this host sends the events
`page_record` and `page_changed` of its own accord (see "Several actors in one
tab"). Neither is asked for and neither is answered.

### Saving a download through a Browser window

The host sends `download_prompt` to the originating `tab` with the transfer
`id`, `url` and suggested `name`. Only that tab can answer it. A person's
window may send `download_answer` with `allow: true` and
`save_in_chromium: true` to continue the original response in Chromium.
The site sees one request, including for a one-use link or a form submission.
The window receives no `download_request` or cookie data for this transfer.
Omitting the option keeps the existing handoff for clients running a fetch
job. Extensions retain their own transfers. A tab holding departures for an
agent cannot opt into the person's save path.

The `download` events identify the same `tab` and `id`. For a window save,
`approved` becomes true on acceptance, including if setup then fails.
The first `progress` ends the prompt. Only `complete` gives a `path` to
the original window. It names a regular file under
`--downloads/tilo-download-XXXXXX/<name>`, where `XXXXXX` is a fresh
six-character suffix. The window opens this file before asking where to
save, removes the staged file and its empty directory, and reports the
save once the chooser commits it. Chromium can retain up to 32 active
and unclaimed window transfers. A `download_cancel` with the owning
`tab` and `id` cancels its active window transfer. Closing that tab
cancels unfinished window saves. Shutdown cleans the host's remaining
staged files.

### Keys and input methods

`key` carries the key's logical name or text in `key` and, optionally, its
place on the keyboard in `code`, a DOM `KeyboardEvent.code` for the keys a
layout changes (`KeyA`–`KeyZ`, `Digit0`–`Digit9`, the US punctuation keys,
`IntlBackslash`, `Space`; another key's code, at most 32 letters and digits,
leaves the key to its name). The place decides the
native key code, so a page's `code` is the key pressed: German z arrives as
`z` on `KeyY`. A Latin letter or digit keeps its own key code, as Chromium
gives it on each layout; a key whose text has no US key (Cyrillic, Greek, an
umlaut) takes the key code of the US key in its place, so Ctrl+С on a Russian
layout is the page's Ctrl+C, and Command+С copies on macOS. Extension
shortcuts name the same Latin letter.

`ready` / `tab_ready` advertise `ime_composition: true`. Such a host takes the
platform input method's composition into the page's focused field as a native
field does:

- `ime_composition` with `text` (at most 4096 UTF-8 bytes) and
  `selection_start` ≤ `selection_end`, the composition's caret in UTF-16 units
  within `text`, sets the text being composed (`ImeSetComposition`). The page
  sees `compositionstart`, then one `compositionupdate` per preedit.
- `ime_commit` with nonempty `text` (at most 64 KiB) replaces the composition
  with it (`ImeCommitText`): `compositionend` carries the committed text. With
  nothing composed it goes in at the caret, as typed.
- `ime_cancel` withdraws the composition (`ImeCancelComposition`);
  `ime_finish` keeps it as it stands (`ImeFinishComposingText`).

The host reports where the person types, so the window places the input
method's candidates beside the text instead of at the view's corner:

- `text_field` says whether the focused node takes text (`editable`), and when
  it does its `purpose` (`text`, `password`, `email`, `url`, `phone`, `number`,
  `search`), `multiline` (text areas and editable documents) and, when the main
  frame's widget can place it, its box: `x`, `y`, `width`, `height` in physical
  pixels. The renderer reports it on each focus change
  (`CefRenderProcessHandler::OnFocusedNodeChanged`, `CefDOMNode` bounds); the
  host asks again when the selection changes and once a scroll or resize has
  settled, and sends it only when it changes. A field in a frame of another
  site goes without a box; read-only fields do not take text.
- `ime_composition_bounds` carries the box of the composition's first line, in
  the same pixels, from `CefRenderHandler::OnImeCompositionRangeChanged`, and
  no box once the composition ends.

The WebView reads them as the field's input purpose and caret: the
composition's box while composing, else the field's first line. Password
fields never reach the input method; their keys go to the page as typed. With
a host that takes compositions, ordinary input method commits reach the page;
the guarded dictation path below is unchanged. The real-host regression sends
a composition to a page input and checks its events, its committed text, both
boxes and the physical key codes:

```sh
python3 crates/engines/chromium-host/chromium/tests/ime_composition.py target/chromium/tilo-chromium-host
```

`--tilo-sealed-documents` starts a host for sealed documents (Mail's reader;
`ready` says `sealed_documents: true`). Its pages never navigate: a main-frame
navigation to anything but `data:` or `about:blank` is cancelled, and when the
person followed a link (a user gesture, not a redirect) it is sent as `open_tab`
for the embedder to open elsewhere; a refresh, a script-less redirect or a frame
goes nowhere, and a popup opens only from a gesture. Network prediction is off,
and the address under the pointer is sent as `link_status` with `url` (empty when
the pointer leaves the link).

Resource navigation uses `scoped_navigation` with a strictly increasing positive
signed-32-bit `request_id`, a `command` (`navigate`, `back`, `forward`, `reload`,
or `history_entry`), and the command's URL or history snapshot/entry fields.
`cancel_navigation` invalidates the matching owner. `navigation_outcome` echoes
that owner, the actual final URL, and an optional failure. Redirects retain the
owner; bootstrap and legacy visual load events cannot complete an owned action.
Renderer termination fails affected owners explicitly; its visual event cannot
invalidate a subsequently admitted recovery. Helper closure fails outstanding
requests. Navigation waits for document-start script registration and the prior
native lifecycle, and replacements stop the prior load without crediting its
callbacks to a new action.

A tab holds no page until its first address. The host creates its browser
with a load it refuses itself (`data:,`, refused in `OnBeforeBrowse` before any
document), so nothing commits: the tab's session history is the engine's
initial entry alone, and the first navigation replaces that entry as it
commits. The first page is therefore the history's first entry from its first
script on: `history.length` is 1, the page's own `history.back()` goes nowhere,
`history` reports no `back`, `back` does nothing and `navigation_history` has
nothing behind the page. Nothing is removed from the history after a page
committed, so there is no moment at which a script could see more. No `uri`
or `loaded` comes for a tab before those of its first address. Until then the
tab shows the empty document its frame began with: where the host names the
address a tab shows (to extensions, in `navigation_outcome`), that is
`about:blank`, as that document's own `location` says.

The refused load is there for the renderer: the engine starts a new tab's
renderer only for a navigation, and the renderer answers the DevTools commands
a first navigation waits for (the document-start scripts). The engine picks
and starts the frame's renderer as it creates the navigation, before it asks
the host; refused there, the navigation leaves the renderer on the empty
document every frame begins with, unused, so the first page loads in it. An
address that needs no request (`about:blank`) could not be refused: the engine
asks about none. A popup needs none of this: it comes from its opener with a
live frame, and its first navigation replaces its initial entry in the same
way.

`tests/first_page_history.py` opens some 250 tabs, one after another and
several at once, and fails if the first script of any first page saw more
than the page itself or its tab could go back; it also prints what opening a
tab costs (`perf chromium tab open`).

A page's own questions (`alert`, `confirm`, `prompt`, and "leave this page?"
from a `beforeunload` handler) are the embedder's to show. `ready` /
`tab_ready` advertise `js_dialogs: true`; a tab that then receives
`js_dialogs` with a boolean `enabled` gets each question as a `js_dialog` event:
a positive `id`, `kind` (`alert`, `confirm`, `prompt` or `beforeunload`), the
asking page's http(s) `origin` (empty for any other page), its `message` and a
prompt's `default_text` (each at most 16 KiB), and for `beforeunload` whether
it is a `reload`. The page waits until `js_dialog_reply` with that `id`, a
boolean `accept` (OK, or Leave) and a prompt's `text` (at most 64 KiB) answers
it. `js_dialog_closed` with the `id` says the page no longer waits, answered or
not (it navigated, or asked another question). A navigation the embedder sends
declines the open question first, as Chromium holds it back while the page
waits. Staying on a page cancels the
navigation that asked to leave it: an owned navigation fails with "The page
asked to stay". A tab that never asked for questions has each declined at once
(a confirm is false, a prompt null) and its page left when it asks to stay, as
closing a tab always leaves it; no page waits on a question nobody sees.

A file chooser a person opens (a click of their own on a file input) is the
embedder's to show as well. `ready` / `tab_ready` advertise
`file_choosers: true` where the host has no panel of its own, which is every
system but macOS: there the host shows the system's open panel itself and
advertises false. A tab that then receives `file_choosers` with a boolean
`enabled` gets each as a `file_chooser` event: a positive `id`, `mode` (`open`
for one file, `open_multiple` for several, `open_folder` for a folder), the
chooser's `title` (at most 256 bytes, empty for the default) and `accept`, what
the input takes as MIME types (`image/*`) and extensions (`.png`), each at most
128 bytes and at most 256 of them. The page waits until `file_chooser_reply`
with that `id` and `paths` answers it: absolute paths, exactly what the person
picked (at most 4096, and one where one was asked for), or an empty list to
cancel. The page then runs what a platform panel's answer runs: its own trusted
`input` and `change` events, or `cancel`. `file_chooser_closed` with the `id`
says the page no longer waits, answered or not: its document left, its tab
closed or moved, a newer chooser took its place, or ten minutes passed with no
answer. Only that reply answers it; no `page` action does. A chooser is a
person's when the click or key the page heard last was the embedder's own
(`mouse_button`, `key`): one that comes while a `page` action runs, or on an
action's click or key however long after the action answered, is never the
embedder's (an action's click is held for `fill_files`, see "Page actions").
A tab that never asked keeps what the
platform does: the host's own panel on macOS, and a chooser cancelled at once
everywhere else, where every page is offscreen and no panel exists. A chooser
to save into is never the embedder's.

A server's sign-in (HTTP authentication, Basic or Digest, and a proxy's) is the
embedder's to ask the person as well. `ready` / `tab_ready` advertise
`http_auth: true`; a tab that then receives `http_auth` with a boolean
`enabled` gets each challenge as an `http_auth` event while Chromium holds the
request: a positive `id`, the `asker`, whether it is a `proxy`, the `realm`, the
`scheme` (`basic`, `digest`; lower case, empty when it is no plain token) and
whether it is a `retry`. The `asker` is where the credentials go and what a
prompt names: the challenged request's origin (`https://example.org`,
`http://127.0.0.1:8080`) for a server, `host:port` for a proxy. The `realm` is
the server's own text, without control characters and at most 256 bytes; it
names nobody and is shown as what the server says. `retry` says the credentials
given last for this asker, realm and scheme were not accepted: a request that
was given them was challenged again. The request waits
until `http_auth_reply` with that `id` and that `asker` answers it: a `username`
and a `password` (each at most 1024 bytes) to go on, or neither to cancel, which
shows the server's own 401 page. A reply naming another `id` or another `asker`
is no answer and sends nothing, so credentials never answer a question other
than the one the person was shown. `http_auth_closed` with the `id` says the
request no longer waits, answered or not: the tab went elsewhere, closed or
moved, its renderer ended, another question took its place, or ten minutes
passed with no answer.

Only the tab's own document asks (the navigation under way, by its address), and
what a document loads from its own origin. A challenge for anything else a page
loads (an image, a frame or a request of another origin) is cancelled at once and
nobody is asked, as current browsers do, so one site cannot put another's sign-in
in front of the person as if it were its own; a proxy's challenge asks whatever
the page is. A challenge whose sender is not the server the request went to is
cancelled too. Requests waiting on one question (the same asker, realm and
scheme) are one question, answered together; a different question supersedes an
unanswered one. A request whose challenge reaches the host only after that
question was answered was on its way to it: it is answered the same way, with
the credentials or cancelled, and nobody is asked a second time. Each request
has the answer once, so a request challenged again after it was given the
credentials is the server refusing them, which is the next `http_auth`, with
`retry`. For this the host keeps the last answer, the password with it, until
the tab's next document, a `clear_data`, or `http_auth` turned off; it goes to
no request of another asker, realm or scheme. A tab that never asked has each
challenge cancelled at once, so no request waits on a question nobody sees. No
event and no log carries a password, and no `page` action answers a challenge
or reads its answer.

No challenge is ever Chromium's to ask. Its own prompt is a window of its own,
on the desktop of whoever runs the host, while the page behind it stays blank
on `ERR_INVALID_AUTH_CREDENTIALS`. Every start of the host sets
`disable-chrome-login-prompt`, which hands each challenge to the host, and a
host the switch is not in effect for ends at once instead of running. The host
then holds a challenge for an embedder that asked, and cancels every other one
itself: a tab that never asked, one whose embedder stopped answering, one that
is closing or moved. The rules are `src/http_auth.h`
(`tests/http_auth_test.cc`); `tests/http_auth.py` runs them against two servers.

CEF callbacks enqueue output without pipe writes. Events have a bounded queue;
only each tab's newest pending frame is kept, and tabs take turns, so a page
painting every frame never drops another tab's last frame. A paint's pixels are
copied once, during OnPaint, straight into the packet that is sent, which the
tab keeps to send again; no CEF-owned pixel pointer or GPU handle survives the
callback. Dropdown popup pixels are composited into a copy of the main image
before emission. A blocked consumer cannot stall the CEF UI thread; a closed
pipe triggers browser shutdown. In a shared host the owning process passes a
client tab's frame on as it arrived, BGRA in the buffer it was read into; only
the process that draws a frame converts it, as it copies the frame out of the
frame memory; the owner's outbox, too, serves its client's tabs in turn.
`tests/frame_transport.py` prints what the host's process and the reader spend
per frame of a full-screen animation, through the pipe and through frame
memory, for the first tab and a routed one, and checks that every change of a
still tab beside it arrives and that two animating tabs both get their frames.

With `--tilo-frame-damage`, which the toolkit always passes, a paint after a
tab's first goes as a damage packet (kind 4): the rects Chromium repainted
(`OnPaint`'s dirty rects, at most 16, else their bounding box) and their
pixels, cut from the frame the tab keeps when the writer takes it. The writer
keeps the rects of every paint a newer one replaced, and sends the frame whole
when it is the tab's first, its size changed, a popup is composited onto it,
the rects cover half of it, or the app asks (`resend_frame`, when it lacks the
frame they change). The toolkit applies the rects to the frame it keeps whole,
converts only their pixels, and repaints and uploads only them.
The engine draws an unchanged page again at times and reports the whole view
repainted: four seconds after a document loaded into the frame its tab began
with (a tab's first page), when it stops holding what was painted before. A
paint that would go whole and is, pixel for pixel, the frame the tab has is
not sent again, unless the app is owed a frame (`resend_frame`, a `resize`,
the tab shown again). Only such a paint is compared.
`tests/frame_damage.py` checks that a blinking caret arrives as small rects
inside its field, that the frame rebuilt from them is the frame the host sends
whole, and prints the bytes per blink each way.

### Page clipboard

On Linux the engine runs with no display server (`ozone-platform=headless`),
and Chromium's clipboard there is the engine's alone: a site's copy button, a
script's `navigator.clipboard.writeText`, `document.execCommand('copy')`, the
person's Ctrl+C and an extension's offscreen document all copied into it and
no further, and a paste got only what the engine copied. The host bridges it
(`src/page_clipboard.h`). `ready` (and `tab_ready`) then say
`page_clipboard: true`, never for sealed documents, and an embedder that
takes the page's clipboard sends `page_clipboard` (exactly `op` and `tab`)
for a tab; a tab of one that does not keeps the engine's own.

- Each renderer runs `src/page_clipboard.js` in every web document,
  extension page and document a page wrote into a frame (`about:blank`,
  `about:srcdoc`, where rich editors keep the text they edit) before the
  page's scripts. Chromium decides what may copy,
  as in Chrome: a copy or cut event fires only for a copy that may happen
  (and a script's own event copies nothing), and `writeText` and `write`
  resolve only once allowed. What the copy took (the selection with its
  markup, the focused field's selected characters, or what a copy listener
  set and cancelled the event for) goes to the host, which sends it as a
  `clipboard` event with `text` (at most 4 MiB), `html` when it has markup
  (at most 1 MiB, dropped when larger) and `secret`: true for a copy from a
  password or one-time-code field, or of a password field's value, which the
  Browser copies as a secret (kept out of clipboard history and device
  sync). The host sends a page's copy only within five seconds of the
  person's click, key or menu choice in the tab, as Chrome's activation
  lasts; an extension's page with `clipboardWrite` copies at any time. A
  page's popup and an extension's panel copy through the page they were
  opened from.
- A paste key (Ctrl+V, Ctrl+Shift+V, Shift+Insert) asks the embedder for the
  system clipboard's text with `clipboard_read` (`request_id`), answered by
  `clipboard_contents` with that `request_id` and `text`, or no `text` when
  it holds none. The renderer keeps the text for the paste, then the key
  goes on to the page, which sees its keydown as ever; the trusted paste
  Chromium starts is replaced by one carrying the system clipboard's text
  for the page's listeners, inserted into the focused field when no
  listener took it. Keys pressed meanwhile follow in order. An answer that
  does not come within three seconds leaves the paste to the engine.
- `navigator.clipboard.readText` and `read` ask the person as Chromium does
  (`permission_prompt`, `clipboard`); once allowed, they read the system
  clipboard's text the same way. The host asks the embedder only for a page
  the person can see, of a site whose clipboard setting allows reading (or
  an extension's page with `clipboardRead`), whatever the page's script did.
- An extension's offscreen document (`chrome.offscreen`, how MV3 extensions
  copy) is no browser of the host's, so no renderer callback reaches it.
  For an extension with `offscreen` and `clipboardWrite`, the tab script
  asks the host once the document is made, and the host runs
  `page_clipboard.js` there over the pipe with the worker's token: a copy
  reaches the bridge (`clipboard.write`) and goes as `clipboard` through the
  page the person used last.

`tests/page_clipboard.py` covers the page and the person (a read the person
allowed is not covered there: that node's Chromium refuses a site's read
without asking); `tests/extension_tabs.py` the offscreen document.

## macOS packaging and sandbox

The application follows CEF's Frameworks directory layout, including each
Helper app variant and the framework's versioned symlinks. The helper initializes
`CefScopedSandboxContext` before `CefScopedLibraryLoader::LoadInHelper`, as
required by modern CEF. The browser process uses an NSApplication subclass
implementing CefAppProtocol. An explicit subprocess path accommodates the
intentional difference between the app name and executable name. Explicit
`main_bundle_path` and `framework_dir_path` resolve from the native executable,
so embedding the engine under the Rust Browser.app does not make CEF search the
outer application for its resources. Local builds
are ad hoc signed; distribution signing/notarization is separate. The generated
framework copy is recreated on each link to keep upstream symlink creation
idempotent. Verify a built/rebuilt bundle with
`python3 crates/engines/chromium-host/chromium/tests/macos_bundle.py <app-path>`.

## Tests

```sh
c++ -std=c++17 -Icrates/engines/chromium-host/chromium/src \
  crates/engines/chromium-host/chromium/tests/protocol_test.cc -o /tmp/tilo-protocol-test
/tmp/tilo-protocol-test
python3 crates/engines/chromium-host/chromium/tests/smoke.py \
  'target/chromium/Browser Engine.app/Contents/MacOS/tilo-chromium-host'
python3 crates/engines/chromium-host/chromium/tests/lifecycle.py \
  'target/chromium/Browser Engine.app/Contents/MacOS/tilo-chromium-host'
```

The smoke test navigates to `https://tilo.so` by default and requires ready,
HTTP 200, a nonempty frame, the closed event and exit 0. `--url` selects another
HTTPS page. Lifecycle cases test EOF, truncated framing, invalid lengths,
malformed JSON, wrong packet kinds and malformed command fields. Startup-time
shutdown may take several seconds while Chromium's subprocesses unwind.

Configured scripts execute at document start in direct HTTP/HTTPS documents.
The host enables the DevTools Page domain and waits for document-start script
registration acknowledgments before executing queued navigation commands.
Explicit configuration updates also apply to the current document. Trusted
script bodies execute directly rather than through page `eval()`, so updates
work under strict script CSP while page-authored eval remains blocked. Internal pages, extensions,
file/data URLs, inherited about:blank/srcdoc and blob documents are excluded.
Execution is deduplicated by document and script configuration; reload
and cross-site renderer replacement receive the current configuration once.

The runtime regression suite exercises those boundaries, key codes and editing,
and Retina frame dimensions/pointer coordinates:

```sh
python3 crates/engines/chromium-host/chromium/tests/native_regressions.py \
  'target/chromium/Browser Engine.app/Contents/MacOS/tilo-chromium-host'
```

## Page actions

`page` reads or operates the page's own document, or a frame's (see
"Frames"), for the browser's `browser.page` actions and answers with exactly
one `page_result` carrying its `request_id`.
`action` is `outline`, `click`, `fill`, `select`, `press` or `submit`.
`src/page_automation.js` runs in a DevTools-created isolated world of the main
frame: it shares the DOM, but page script cannot see or call it (the regression
suite checks this from the main world). An outline lists landmarks, headings,
text and interactive elements; interactive elements carry refs
`d<document>e<element>`. Documents are numbered across the host's tabs, so a ref
never resolves in a later document or another tab. Nothing a page action kept
of a document (its script world, its refs, its frames) outlives it: when the
page commits a new document all of it is dropped, so a script context of the
document before is never taken for one of the next, whose renderer may be
another that numbers its contexts from the start again. What a secret field
holds is reported by its length only. Clicks and keys go through CEF's own input
path, so pages see trusted events with user activation; fill, select and submit
edit the DOM and dispatch the page's input, change and submit events.

An action that operates the page answers once the page has handled its input,
with `navigation` saying what that did. `started`: the page began a main-frame
navigation, or planned a form submission, while handling it; the answer then
waits for that load (up to ten seconds) and carries the new URL, `navigated` and
`loading`. `possible`: it had not, and may still navigate on its own; a click
grants the user activation Chromium attributes a later navigation to. Such a
navigation is not the action's answer: it arrives in the `network` log as its
document request, marked `navigation` with Chromium's `user_gesture`. `none`:
the action ran none of the page's code (reading, reader view).

A drawn `path` sends each point once the page has heard the one before (a
move the page has not handled yet reaches it together with the next, as one),
so a line through seven points is six strokes, one to each point after the
first, on a busy page as on an idle one. The button then comes up where the
pointer is, with no move of no length before it. A page that says of two
points in a row that it did not hear them is sent the rest a frame apart.

A key named by a letter reaches the page as that letter on every system: an
upper-case one carries Shift for its own events on Linux, where the engine
reads a key from its key code and Shift alone.

A click that opens a file chooser holds it for `fill_files` on every system;
the platform's own panel is never opened for an action, and neither is the
embedder's picker (`file_choosers`), which is a person's alone.

```sh
python3 crates/engines/chromium-host/chromium/tests/page_actions.py target/chromium/tilo-chromium-host
```

### Reading a page

A read follows the tree a person sees, the flat tree: an element with an open
shadow tree is read as that tree, a slot as the nodes it was given, and as its
own children only when it was given none; a slot handed on to another shadow
tree's slot is followed in its turn. No element is left out for its name, its
role or its lack of one: only what is not laid out is (`display: none`, the
`hidden` attribute, `visibility: hidden`, `aria-hidden`, what a closed
`details` or `content-visibility: hidden` folds away). An element whose
display is `contents` has no box and is laid out as what it holds, so it is
read through: a slot is one, and so is an article a page sets in a grid.
`find`, `search`, `fields` and reader view read the same tree, and a ref
inside a shadow tree acts like any other. A closed shadow tree is out of a
page script's reach: a custom element that draws from one is listed in one
line that says so and carries its ref, for a `capture` of it. A `pre` is a
block of code, read as `code "…"` with its line breaks and indentation kept
(a long one a part to a line, broken between two of its own lines); code
named inside a sentence stays a word of the sentence.

An outline line of text carries a paragraph whole; names and values stay
short. Running text the page parts with two line breaks, as pages without
paragraph elements do, is a line to each part. A run longer than 2000
characters goes on in the next line, broken at the end of a sentence, so no
word of the page's text is left out. One read carries at most 1200 lines or 100000
characters. A read that stops short says so in its message and its last line,
with the line to read on from: `outline` takes an optional `from`, the number
of the line to start at (the first is 1, the most 1000000). The page is walked whole on each
read (up to 20000 lines), so a line keeps its number between reads of a page
that has not changed. Reading on does not move the baseline `changes`
compares with; only a read from the top does. A `from` past the page's last
line is refused.

A `scroll` answers with how far it went and where it left what it scrolled
(`Scrolled 700px down, to 1400 of 23400; nothing changed`, or `Did not move,
at 0 of 23400`), then with what changed in the outline. A scroll by a distance
goes that distance from wherever the box stands. The wheel is turned toward
the place asked for and what is left is measured from where the box stands
after each turn, so a turn the page shows late, or drops, neither stops the
scroll short nor carries it too far. A box asked to go further than it holds
is turned once more at its end, for a page that loads more there. A turn goes
out as wheel events of at most one page of the box each: where the engine's
wheel is a mouse's (Linux), Chromium carries a box no further than a page of
itself for the wheel event that begins a scroll, and the events behind it in
full. A turn that still carries a box only part of the way, with room left to
go, is as far as a turn goes there, and the turns after it are that long. Each
turn is made over the box where the page has it then: a page that grew above
the box while the wheel turned has moved it, and a box moved out of view is
turned no further, which the answer says (`the page moved the box out of view
while the wheel turned, so it stopped there`). On a page
its caller has not read, a scroll says so in place of the changes and does not
answer with the page.

`action: "search"` with `text` (1 to 200 UTF-16 units) and optionally a
`frame`, whose document is then the one searched, answers with the outline
lines that hold those words in any letter case: `data.total`, and up to 30
`data.matches` of `line` and the `text` around the match, also printed as
`line: text`. A match's line is a `from` to read on from. It reads what the
outline reads, so a secret's value is found by neither. Words on either side
of a link, or in two paragraphs, are on separate lines. `find` names controls
and headings only; its refusal says words are found by searching. A search or
a find that names no `frame` looks on in the frames the page shows (see
"Frames"), and one that comes up empty there too names the frames to look in.

`action: "settle"` with `quiet_ms` (50 or more) and `timeout_ms` (at most
20000) answers once the document has loaded and nothing in it or its
resources has changed for the quiet time, or at the timeout: `data.settled`,
`waited_ms`, `mutations` and `resources`, and `Settled after 563 ms` or `Still
changing after 10000 ms`. Quiet is all that wait knows of. A page that shows
"Loading..." and waits on a timer or a server changes nothing meanwhile, and
is settled while what it loads has not arrived.

A caller that knows what the page will say names it. `text` is words the page
must say and `gone` words it must no longer say, each 1 to 200 UTF-16 units;
given both, both must hold. The wait then ends when a read of the document
says so or at the timeout, whatever `quiet_ms` is, and never answers
`settled`. `data.appeared` (of `text`) and `data.gone` say whether each held
and `data.timed_out` whether the wait ran out; `data.line` is the number of
the outline line that says `text` and `data.gone_line` of one that still says
`gone`, each printed in `outline` as a search prints a match
(`12: - heading "Hello World!" level=4`) and a `from` to read on from. The
message says the same: `After 5012 ms the page says "Hello World!" (line 12)
and no longer says "Loading..."`, or `Timed out after 3004 ms: the page does
not say "Hello World!"`. A wait that ran out is an answer, `ok`, and never a
failure: the caller decides what it means. Words that were not on the page
when the wait began are gone at once (`does not say`).

The words a caller waits for are often the next page's. A page that leaves
its document while a wait for words runs has not ended the wait: the document
the page went on to is waited on for what is left of the time, and the answer
says so (`data.page_left`, `…, in the document it went on to`), with
`waited_ms` counted from the wait's start. A second leaving is `page_changed`.
A frame that moves on to another document is waited on the same way.

A read is not answered by the page leaving its document either. An `outline`,
`changes`, `find`, `search`, `fields`, `forms`, `at` or `capture` in flight
when the page's own document is replaced has read nothing it can answer with,
and ran none of the page's code: when the load ends it is asked again, from its
start, of the document the page went on to, as the same request with what is
left of its time. It answers with what it read there, or is refused; a page
that never stops leaving its documents ends it as `timeout`. No read answers
`ok` without what it read.

The words are found as `search` finds them, in the lines a read prints, in
any letter case. So what the page holds without showing (a spinner it has
hidden) is not said, words in an open shadow tree are, and words of two lines
are no match. With a `frame` the frame's document is the one waited on;
without one only the page's own document is, and the frames it shows are not
looked in. A read that stops short of a very long page's end says so of words
it did not find (`data.partial`, `as far as a page is read`). Words outside
their bound are refused as `invalid_request`.

Each look for the words is a read of the whole document, so the page is not
looked at every frame. It is looked at when the wait begins; after a change in
the document, or in a shadow tree a look has met, and then no sooner than nine
times the length of the look before and never within 50 ms of it, so that
between its first look and its last a wait spends at most a tenth of a busy
page's time looking; once a second while nothing changes, for what a page
shows without changing its document (a style that runs out, a field's value);
and once more at the timeout, so an answer that the words never came has just
looked. A look costs what one `search` of the page costs. `data.checks` counts
the looks and `data.read_ms` the time they took.

`action: "table"` reads tables as rows, which an `outline` prints a cell to a
line. With an `element` it reads the table that element is or sits in; without
one, every table the document shows: `table` elements and the roles `table`,
`grid` and `treegrid`. A table whose role says it only lays the page out is
none, and one that holds other tables is left out and counted in the message,
to be read by its ref. `data.tables` holds for each its `element` (the ref),
`name` (its caption or label), `columns`, `from`, `total_rows` and `rows`, a
row being the texts of its cells in the header's order. A cell merged over
several columns or rows stands in every place it covers, so every row is as
long as the header, and `merged` counts such cells. The header is the table's
`thead`, or the rows at its top whose every cell is a header, at most four; a
header of several rows names a column by all of them (`Price / Monthly`), and
a table without one has no `columns`. A row that is not laid out is no row. A
cell says the words it shows, at most 400 characters, and never what a field
in it holds; one that shows a mark instead of words says the mark's name. One
read carries at most 200 rows of a table and 50 000 characters of cells over
all its tables: a table that goes on says `next`, the row to read on from with
`element` and `from` (rows count from 1 below the header). A `from` past the
last row or without an `element`, and an `element` in no table, are
`invalid_request`. A table in a shadow tree is read by a ref inside it. What a
cell says is the page's own words, as with every read.

`action: "reader"` with `enabled` shows the document's article alone and puts
the page back when turned off. The article is the `article`, `main` or
article-body element whose paragraphs hold the most text, else the block whose
own paragraphs do. A page without paragraph elements is read by the text its
blocks hold themselves, outside their links: an essay set in the cells of a
layout table is its table, and one run on in a single block (line breaks
between its paragraphs, font tags around it) is that block. What an old page
says of its looks in attributes is left behind. A page with less than 500
characters of such text answers `no_article`.

### Frames

A frame is its own document, and often the one that matters: a site puts its
cookie question, its payment form or its sign-in in a frame, usually of
another site. A frame of another site runs in a renderer of its own, and
nothing reaches it from the page around it. The host asks the engine which
frame an `iframe` element holds (`DOM.describeNode`) and runs the same
isolated-world script in that frame's own process, on the connection the
page's inspector hands out for it (`Target.setAutoAttach`, flattened, frames
only, never holding a frame's document back). Web security, site isolation
and the sandbox are as they were.

- **A frame has a number.** A read lists a frame as
  `iframe "Privacy choices" [frame=3] src="…"`. The number is the tab's: a
  frame is given it when a read first lists it, and keeps it while its own
  document moves on and while other frames come and go around it. It is the
  element that holds the frame that is numbered, so a frame the page takes
  out and puts back is another frame with another number. A number is not
  passed on to another frame; only after 999 are the numbers of pages long
  gone given again. `frame` takes the number, `frame=3` or `[frame=3]`.
- **A ref carries its frame.** A ref says which document it was read in, so
  an action on an element of a frame (`click`, `fill`, `select`, `press`,
  `submit`, `fill_files`, `capture`, `hover`, `drag`, `path`, a `pointer`
  step) runs in that frame without `frame`.
  `outline`, `changes`, `find`, `search`, `fields`, `forms`, `fill_form`,
  `scroll` and `settle` take `frame` to read, answer or turn a frame's
  document. A `frame` named beside a ref is the document the action runs in.
- **The page's read shows what its frames hold.** An `outline` of the page's
  own document reads up to 6 of the frames the page shows (visible, and at
  least 40 by 20 CSS pixels), 40 lines of each, under the line that lists the
  frame, with refs that act in it. The message says how many lines came from
  frames (`Read 12 lines, and 6 lines of frame 3`), and a frame with more
  says to read the rest by its number. A frame nobody sees (a tracker's
  pixel) is listed and not read. A frame inside a frame is listed among its
  holder's lines and read by its own number.
- **A find and a search look on in the frames.** With no `frame` named, a
  `search` whose words the page's own document does not say, and a `find` it
  has no match for, look in the frames the page shows (the same six a read of
  the page reads), and with `frames: true` they look there as well as in the
  page. A search's match in a frame carries `frame`, is printed
  `frame 3, 12: text`, and its line is a `from` to read on from with that
  frame; `data.total` counts every match and `data.page_total` the page's
  own. A find counts the matches of every document it looked in together, the
  page's first, by the closest way any of them matched (the whole name, then
  any letter case, then a part): one match answers with its `frame` beside
  the ref, which acts there; several without `nth` are refused as `ambiguous`
  and listed with their frames, and `nth` counts across them. With a `frame`
  named, that document alone is looked in.
- **A gesture in a frame.** `hover`, `drag` and `path` on an element of a
  frame run in the frame's document: the element is brought into view there,
  the frame in the page, and the engine's pointer goes where the two put the
  point. Both ends of a drag are elements of the one frame; an end given as a
  point, or in another document, is `invalid_request`. A `fill_files` in a
  frame sets the files of the frame's own input, and a click that opens its
  chooser holds it as in the page.
- **A point over a frame is the frame's.** `at` takes a point of the page.
  Over a frame it answers with the frame's own element, through frames inside
  frames: `data.frame`, a `ref` that acts there, and
  `… is at 310, 240 in frame 3`. A frame that cannot be read is answered as
  the `iframe` the page holds at that point. `at` with a `frame` is refused:
  a point is the page's.
- **Gone is said.** `frame_gone`: the number was given and its frame has left
  the page, with its element or with the page it was on. `no_frame`: no read
  of this tab printed that number. `not_ready`: the frame is between two
  documents; ask again. A ref read in a frame document that is gone is
  `stale_element`, as on the page.
- **What is done in a frame is done to the frame.** An action in a frame
  answers `navigation: "none"` unless the page itself left. A click or a sent
  form there answers once the frame has settled or gone on to its next
  document.
- **The record and the review cover frames.** See "Several actors in one
  tab".

### Several actors in one tab

A tab may be worked in by more than one actor at once: two agents, agents on
other devices, an agent and the person reviewing what it did. `page` takes an
optional `actor`, a name of 1 to 64 UTF-16 units the caller gives whoever asks.
The engine trusts it as it trusts the rest of the command: the app decides who
may act and passes the name of the invoker it admitted.

- **Each actor reads its own changes.** `changes` answers with what changed
  since that actor's own last `outline` or `changes`, per frame. Another
  actor's read takes nothing away from it. A caller that names no actor is
  the one unnamed actor.
- **Actions take turns.** A request that arrives while another runs waits and
  runs in the order it came; it is not refused. At most 32 wait, each for at
  most 30 seconds, after which it is answered `busy` as never run. A private
  `text_input` request never waits and is still answered `busy`.
- **A cancel names its request.** `page_cancel` takes an optional
  `request_id`. A request still waiting is answered `cancelled` as never run;
  the one running is stopped as before; any other request is left alone.
  Without `request_id` it stops the request that is running.
- **The tab keeps a record.** Every action that operates the page (`click`,
  `fill`, `select`, `fill_files`, `press`, `submit`, `hover`, `drag`, `path`,
  `pointer`, `scroll`, `reader`) is set down when it ends: `seq`, `time_ms`,
  `actor`, `action`, `ok` (and `code`), `message`, `url` (and `to_url` when
  the page left it), `navigation`, the `target` it acted on as `role`, `name`
  and `nth` (what `find` takes, so it still names the element after the
  document's refs are gone), the `text` it wrote and the `values` it chose.
  An action in a frame carries `frame` (the number the tab called the frame
  by then), `frame_name` (the title or name the page gave it) and `frame_url`
  (the origin and path of the frame's own document), which still say which
  frame it was once the number names nothing.
  What was written into a secret field is never recorded, whatever wrote it
  (the entry then carries `secret: true`), and nor is text the page refused.
  Reads take no place in it. `page` with `action: "log"` and `since`
  answers with the entries after that place, `next`, `more`, `dropped`, the
  action `running` and how many are `waiting`. It reads nothing of the page,
  so it answers at once whatever is running. `running` is an operating action
  this host is carrying out now: a read that is running, or an action its
  caller has not sent yet, shows as neither. The record holds the newest 1000
  actions of the tab and lasts as long as the tab.
- **No secret is in the record.** A field is secret by its nature: a password
  field, a field whose `autocomplete` says it holds a card detail (`cc-…`), a
  current or new password or a one-time code, and a field the page draws as
  dots (`-webkit-text-security`). A password field stays secret for as long
  as its document lives, so a page that shows a password on request (its
  field turned into plain text) is still read by length only; what
  `autocomplete` or the page's style says of a field holds while the page
  says it. What is written
  into such a field is in the page and nowhere else. Its record entry carries
  `secret: true` and no `text`, whether or not the caller marked the fill
  `secret`. A `press` that writes a character there answers `Pressed a key in
  a secret field` and is set down so, in the record and in every `others`
  note. `fill_form` does not place it (`secret_field`). A key pressed without
  an element goes where the page's focus is: the page says which field that
  is (the entry's `target`), and when focus is inside a frame, the frame's
  document is asked in turn; a character written where the focus could not
  be read is not named either. Every read (`outline`, `fields`, `forms`,
  `search`) says of a secret that it is set, by its length. A fill still
  needs `secret: true` to write into one (`secret_field` otherwise): that is
  the caller's consent, and not what keeps the text out of the record.
- **What a person types is in the record.** Direct input, typed or chosen
  straight in the page, is set down too: one entry to a burst of editing one
  field, which ends when the person stops for a second, leaves the field,
  commits it (a box ticked, an option chosen) or an action begins. The entry
  has `how: "input"` and no `action`, an empty `actor`, `ok: true`, the field
  as its `target` (`role`, `name` and `nth`, as an action's), the `text` the
  field then holds as `fields` would give it, `message`, `url`, `time_ms` and,
  in a frame, the frame fields. Of a secret field it carries `secret: true`
  and no text. It takes the next `seq` when it is set down, so a reader of
  the record sees it in order among the actions around it; one that ends
  while an action runs is set down right after that action. An agent's own
  input (the keys of its `press`, its fills, the clicks of its gestures) is
  that action's entry and is not set down again. No answer carries such an
  entry, so the host says it: the event `page_record`, with `tab`, `seq` and
  the `entry` as `log` lists it. A named actor's next answer lists it
  among `others`.
- **What a window held is in the record.** A tab told `hold_departures` holds
  what its page is about to send until the app answers: a form submission or
  a request with data (`held`, answered by `departure_answer`) and a download
  (`download_prompt`, answered by `download_answer`). The record says so in
  two entries no action made, both with `how: "hold"` and `ok: true`. The
  first is set down when it is held: its `action` is what waits (`submit`,
  `request`, `download`), its `actor` that of the operating action running
  then (empty when the page sent it on its own), `url` the page, `to_url` the
  origin it would go to, and `message` its method and that origin
  (`POST https://visa.example`), or of a download the file's name (at most
  120 bytes) and the origin. The second is set down when it ends, with the
  same `to_url` and `message`: its `action` is `allow`, `keep`, `drop`,
  `too_many` or `gone`. Who answered is the person's answer to the
  asked record the app raised, kept there and not here: the ending entry's
  `actor` is empty. `departure_answer` and `download_answer` may say
  `reason` `full` when the app turned it away at once as one more than it
  asks the person about, set down as `too_many`. No hold waits for good:
  one no app answers within three minutes, or within the `wait_ms` (1000 to
  600000) the app names with `hold_departures`, the host drops itself as one
  nobody answered (`drop`, then `held_closed`), and a held download it
  discards the same way. Neither
  entry carries a request's body, a field's value or a secret. Each takes the
  next `seq` when it is set down, after the action that is running, and is
  told by `page_record` as direct input is. When the tab's main frame shows
  another document, every hold of the tab ends: nothing of it leaves,
  `held_closed` says so, and the record sets down `gone` with the page it was
  held on as `url`. An answer that comes after that answers nothing, so a
  held submission is never issued again from another page. A download the
  page offered is not ended by this: the offer is the host's, not the
  page's. A tab that closes ends its holds the same way and sets nothing
  more down: its record ends with it.
- **The engine says when the page changes itself.** The event `page_changed`
  tells whoever reviews a page that something other than an action's own edit
  changed what a field holds or what a form asks, so nobody reads the page
  again and again to find out. It carries `tab`, `document` (the number that
  document's refs carry), in a frame `frame`, `frame_name` and `frame_url` as
  a record entry does, `forms` (each form whose shape changed: `form`, with
  its `signature` and `offers` now, or `gone: true`) and `fields` (at most 8
  changed fields, `more` counting the rest: `element`, `role`, `name`, `how`,
  and `form` and `question` when the field answers one). `how` is `page` for
  the page's own script and `input` for what a person typed. It never carries
  what a field holds: that is read with `fields`, which says a secret by its
  length. What inputs, selects and text areas hold is compared every 400 ms
  (a script that writes a value sends no event), a form's shape when the
  document changed, and a document sends at most one event in 250 ms, so a
  page that rewrites a field forty times in two seconds is told a few times.
  A field in an open shadow root is compared like the rest once a read of
  the page's forms has met it. An editable region is told when it sends an
  input event of its own, not when a script rewrites it.
- **An actor is told what the others did.** An answer to a named actor
  carries `others`: the newest eight record entries of other actors since
  that actor last heard from the tab (`others_earlier` counts older ones). An
  operating action's own answer carries its `seq`. A refusal carries both as
  an answer does: what the others did is often why an action was refused.
  `seq`, `next`, `dropped` and `time_ms` are numbers that may arrive written
  as doubles (`3.0`); they are whole.
- **A form is reviewed by who set each field.** `action: "fields"` lists every
  field of the page's own document, and of up to 8 frames this tab has read
  or acted in (each such field carries `frame`, and its line stands under the
  frame's `iframe` line), or of one named `frame` alone, with what it holds
  now and
  `set`: `how` is `action` (with `by` and `seq`), `input` (typed straight into
  the page, as a person does) or `page` (the page's own script), and
  `changed` when the field no longer holds what was set. Secrets are listed
  by length. A field nothing set since the page was first read carries no
  `set`. It reads values and the page's own validity without dispatching
  events, and takes no place in the record.

Attribution of edits is by time: an action opens a window its own input lands
in, which each edit it causes extends, so direct input within 1.5 seconds of an
action's last edit is read as that action's. Tracking starts when the document
is first read or operated, so what was typed before that carries no `set`, is
not set down in the record and sends no `page_changed`.

### A form as typed actions

`action: "forms"` reads the document's forms (or a named `frame`'s) as what
they ask. Each form has an id (`form1`, `form2` in document order, the forms
that stand in shadow trees numbered after those of the document's own tree;
`page` for fields in no form), a `label` (its own name, else the heading it
stands under),
its `method` and `action` path, a `signature`, `offers` and its `submit`
buttons by label. Each field has a `name`, a `kind` (`text`, `email`, `tel`, `url`,
`number`, `date`, `time`, `datetime-local`, `month`, `week`, `range`, `color`,
`choice`, `choices`, `flag`, `secret`, `file`), its `choices` when it offers
them, `required`, `locked`, the `value` it holds and the ref (`element`, or
`elements` for a group) its own action takes. Radios of one name are one
`choice`; checkboxes of one name are one `choices`; a select's empty option is
no answer and is not listed. A label two fields share is said with its group
(`"Date of birth: Day"`). Hidden and disabled controls are not listed. The
signature is a hash of the method, the path and every field's name, kind and
whether it is required, so it names the same form on a later visit and stops
naming it once the form asks something else. `offers` is a second hash beside
it, of the answers each choice question offers: a form whose list of dates is
another list tomorrow keeps its signature and has other `offers`. The outline
prints an answer that is a control of its own (a radio, a checkbox of a group)
with its ref.

A `fill` or a `select` that makes a form ask something it did not ask before
says so in its message (`; the form now also asks "Which country?"`). `fields`
names each field by the question it answers as well: `form`, `question` and,
for one answer of a group, `answer`, and its outline line starts with the
question.

`action: "fill_form"` answers a form: `form` (an id or a signature, 1 to 64
UTF-16 units), `answers` (an object of at most 200 names of 1 to 200 units,
each to text of at most 65536 units, a number, a boolean, or a list of at
most 64 strings of at most 1024 units for `choices`) and optionally `submit`
(`true` for the form's first submit button, a button's label of 1 to 200
units, or `false`, which is the same as leaving it out) and `cross_origin`
(a boolean, as on `submit`: a form that sends its data to another site is
sent only with it). With `frame` it answers a form of that frame's document,
as `forms` with the same `frame` read it. Answers are placed in the form's own order, and
the form is read again after each, so an answer that opens a question is
placed before the answer to it. A name matches exactly, or in any letter case
when only one field is like it. The answer's `data` carries `results` (one per
answer: `ok`, or `code`, `message` and the field's `element`), `set` (name and
the value placed), `submitted`, `now_asks` (fields that appeared),
`unanswered` (required fields still empty), `signature` (the form as it was
answered) and `became`: the `signature` and `offers` a read of the form gives
once the answers were placed, so a caller knows at once that the form now asks
something else or offers other answers. Placing is the same DOM edit and
events `fill` and `select` make; a checkbox or radio is clicked through the
DOM.

What it does not place is refused per field, for the caller to do with that
field's own action: `secret_field` (use `fill` with `secret`), `needs_files`
(`fill_files`), `needs_typing` (an editor `fill` types into), `no_option`,
`not_editable`, `rejected`, and `no_field` for a name the form does not ask.
A form with an answer not placed is not sent, nor one with a required field
empty or invalid; the message says which. A call that places nothing and
sends nothing fails with the first refusal's code. A page that has forms, none
of them the one named (by a signature it no longer has, or an id the page does
not have), answers `form_changed`; a page that has no form at all answers
`no_form`. `fill_form` takes a place in the tab's
record with its `answers` as placed; `forms` is a read and takes none.

On a page built of components a form's questions are the fields a person
sees in it, found along the flat tree a read follows. A field in a component's
open shadow tree belongs to no form of the page's tree, and neither does a
field the page hands a form component through a slot: each is a question of
the form it is drawn in, in the place it is drawn, and a form that stands in a
shadow tree is a form of the page like any other. A field of a shadow tree is
named by the label its component draws for it (the words handed to the label
through a slot included), else by what names the component: its
`aria-label`, a label of the page that is for it or around it, its `label`
attribute. A component that takes part in a form through the page's form
association (ElementInternals) and draws no input, select or text area is a
question itself: a `flag` answered by a click when its role is `checkbox` or
`switch` (so is any component with such a role), the form's submit button
when its `type` says so, and otherwise a question that carries `unreachable`
and is not answered by name: `closed_shadow_tree` when the component is drawn
from a closed shadow tree, which no page action reaches, `no_field_of_its_own`
when it draws a control of its own making. An answer for it is refused with
`unreachable_field` and its ref. A page without components is read as it
always was, and on any page a form whose fields are all its own keeps its
number, its questions and its signature.

A form is sent by its own path: its own submit button as the submitter, else
the form's submit. A button a component draws is no submitter of the form, so
it is pressed, and the form is listened to: `submitted` is true when the form
then sent, and when it did not, `pressed` names the button and the message
says the form sent nothing, since what the page did then is its script's. A
page that takes the form's sending in its own script and keeps the form from
leaving is said with `taken_by_page`.

A frame's forms are its own document's: `forms` and `fill_form` read and
answer them with `frame`.

### A text kept for one site

A `fill` may carry `at` and `into` beside `secret: true`: the origin its text was released for
(`https://example.com`, as `location.origin` spells it) and the kind of field it is for
(`password`, `code` or `value`). Such a fill is the engine's half of filling in something a
person keeps for one site, which whoever asks for the fill never holds itself.

The engine decides where the text goes, in the step that writes it:

- only in the page's own document. A fill that names an element of a frame is refused with
  `foreign_frame` before any script is sent to the frame, whatever site the frame is of;
- only where that document's own origin is `at` (`another_site` otherwise), so a page that was
  sent on to another address, or left since the caller read it, gets nothing;
- only into a page that arrived over https or from this computer (`not_secure`);
- a `password` only into a password field (`not_a_password_field`), and anything only into a
  field that takes text (`not_a_text_field`);
- never into a form that sends to another site (`foreign_form`).

A field filled this way is a secret from then on, whatever its type: every read says that it is
set and how long, and none of what it holds, and a field that is no password field is drawn as
dots. A plain `fill` with `secret` and no `at` is unchanged.

What this does not decide: the page that receives the text is the site's own, and its scripts
read their own fields.

### Private guarded text input

`text_input` is a separate backend protocol; it does not activate page-agent
logging. `prepare_text_input` leases the currently focused editable element and
selection, returning only a random opaque `data.lease`. After explicit desktop
consent, `start_text_input` validates that same original snapshot and starts one
bounded recording session without changing its lease or edit stamp. The host
waits for that acknowledgement before launching recognition. `check_text_input`
validates that same lease without acquiring a replacement. `commit_text_input`
requires that lease and at most 4096 UTF-8 bytes of `text`;
`cancel_text_input` retires it. Each request has a positive `request_id` and
answers with a private `text_input_result`, rather than `page_result`. The SDK
adds a five-second admission expiry; late requests fail before editing. Private
commands are never retried after an ambiguous renderer response.

Warm preparation expires after three minutes. Explicit consent can activate the
unchanged original lease once, with a fixed three-minute active-session bound;
checks and repeated starts cannot extend it. The combined warm/active lifetime
is bounded by six minutes, matching the native preparation/consented session
phases. Cancellation after start acknowledgement revokes only that original
receipt scope. Focus loss, navigation, input, composition and observed eligibility
changes retire the lease; composed shadow and same-origin frame ancestors participate in eligibility,
and transient style/class masking or read-only changes also retire it. A stale
cancel cannot retire a successor. Final
validation includes the current value and selection. Page `beforeinput` handlers
may cancel the edit; their changes are revalidated before Chromium's synchronous
`insertText` command. That path preserves native undo/redo. There is no fallback
to setting a value, focusing another field, clipboard or synthetic keys.

Private preparation probes focus in bounded isolated frame contexts without
extracting field content. Subsequent checks, start and final stay pinned to the
original frame ID, loader and context; replacement refuses the old lease. A
failed non-editing check can observe frame retirement with a read-only frame-tree
query, without retrying an evaluation. Ambiguous commits remain unknown.
Cross-origin/opaque ancestors and unobservable contexts remain closed; no
universal-access world, origin bypass or debugger pause is requested. Private
text operations also grant no site transient user activation. Public
page-agent actions retain their existing main-frame contract. See the
[upstream frame-context protocol](https://github.com/ChromeDevTools/devtools-protocol/blob/master/pdl/domains/Page.pdl).

Real-host regressions cover text inputs, textareas, open-shadow inputs, same-origin
iframe fields and rich contenteditable selections, including Unicode replacement, undo/redo, changed
focus/content/selection, cancellation, navigation and protected-field rejection:

```sh
python3 crates/engines/chromium-host/chromium/tests/guarded_text_input.py target/chromium/tilo-chromium-host
```

Composition observation is registered in the private text-input world at
new-document creation, before queued navigation is released. Missing or active
state refuses admission, including preedit before the first private Prepare.
Synthetic end events cannot clear a trusted native start. The actual Blink
composition probes additionally use a test-only inspector in a private network
and PID namespace, with an empty hardware device tree. Production opens no
inspector port. On Linux, after building the host:

```sh
bwrap --unshare-all --die-with-parent --new-session \
  --ro-bind /usr /usr --ro-bind /lib /lib --ro-bind /lib64 /lib64 \
  --ro-bind /etc /etc --proc /proc --dev /dev --tmpfs /tmp \
  --ro-bind "$PWD" /work --chdir /work --clearenv \
  --setenv LANG C.UTF-8 --setenv HOME /tmp \
  --setenv TILO_TEST_PRIVATE_NAMESPACE 1 \
  -- /usr/bin/python3 crates/engines/chromium-host/chromium/tests/native_composition.py \
  target/chromium/tilo-chromium-host -v
```

The SDK now exposes a private deferred receipt to the compositor's native field
bridge. A queued final waits for any outstanding check of its original lease;
focus loss and canceled receipts prevent unadmitted insertion. The compositor
keeps the complete private transcript until acknowledgement. Refusal or unknown
delivery enters ten-minute recovery with explicit Copy/Discard; it never retries
or retargets automatically. Standalone Wayland runners now consume the same
contract through `tilo_text_input_v1`: content-free original-field stamps and
operation ACKs accompany standard text-input-v3 final delivery. Preparation
enables the original deferred field for voice only; consent waits for the
renderer start ACK before recording. The marked final is consumed before public
app event dispatch, and focus changes or late cancellations cannot redirect it
to a successor. With a host that does not take compositions
(`ime_composition`), ordinary composition and OSK remain closed outside this
voice session. Real Wayland protocol and bound native App dispatch tests qualify those
separate production boundaries; a complete standalone-window/microphone journey
remains an acceptance check.

The mounted `browser-text-input-qualification` example exercises the real
retained `Framed` host with both a direct `WebView` and a production `Decorator`
wrapping it, against a synthetic HTTP fixture. Both run the same journeys; the
wrapper must preserve the inner private receipt and deferred acknowledgement
requirement. All 48 mounted journeys pass, including search, telephone, URL and
plaintext-only fields with start/final ACK, Unicode selection replacement and
native undo/redo. It requires an owned disposable profile and the actual CEF helper. Run it as a non-root user
(the same Chromium sandbox policy as the backend suite):

```sh
python3 crates/engines/chromium-host/chromium/tests/mounted_text_input.py target/chromium/tilo-chromium-host target/debug/examples/browser-text-input-qualification
```

Build the SDK example in the same execution environment as the helper. Backend
fixtures and mounted SDK fixtures prove distinct boundaries; they do not prove an assembled physical
microphone journey. Chromium's one-batch rich-text insertion preserves inline
bold markup and native undo but can convert an adjacent space to `&nbsp;`; the
fixture asserts its exact HTML and exact undo/redo, alongside native typing.
Cross-origin frame ancestry, fields without a DOM selection API (including
email/number inputs), closed shadow roots and an already-active composition at isolated-world
startup need additional renderer lifecycle support before admission.

What an agent host relies on — the process budget (the browser, its storage
service and one renderer per site; Linux adds its sandbox zygotes), hidden
pages painting nothing yet answering page actions, and the paint stream's
`paint_capture` / `paint_resource` ops (a capture that names fields, `shown`,
is answered with `paint_shown`: what each field shows where that is not what
it holds, a date as the engine words it, read from the engine's own tree
inside the field and never from a password field; and one that names family
lists, `faces`, with the generic family the engine sets each like on this
machine, measured in a world of the page's frame its scripts do not share):

```sh
python3 crates/engines/chromium-host/chromium/tests/agent_host.py target/chromium/tilo-chromium-host
```

What a shared window hands over — a real page, captured as Browser captures it
(drawn from its pixels, a display list only while a session shares the window
with someone watching), drawn by the web view and put whole into the share's
outbox within seconds of being asked, for a share that starts on a loaded page
and for one that starts before the page loaded, with what the page's fields
hold (the toolkit's `page-share-probe` example plays the session's ask). What
is handed over is compared, item by item, with what the engine laid out: each
page measures itself (every line box, the class of face the engine set it
in, what every control holds) and the suite holds the page that arrived to
it, for a styled article, a table, a form with every common control and two
secrets, text in both directions with emoji, and a zoomed page:

```sh
cargo build --locked -p tilo-ui-model --features webview --example page-share-probe
python3 crates/engines/chromium-host/chromium/tests/page_share.py target/chromium/tilo-chromium-host target/debug/examples/page-share-probe
```

## Native blocking

A request-context handler checks HTTP(S) resources, including dedicated-worker
and service-worker requests, against a local adblock-rust instance. Request initiator origin
and resource type are retained; subdocument navigation falls back to the parent
frame rather than mistaking the destination frame for the source. Compiled snapshots are published atomically;
requests already in flight retain their original snapshot. No request waits for
Rust UI IPC. Exceptions, replacements and rewritten URLs use the engine result.
Redirect resources are served from owned bytes at the original request URL.

Renderer-local matchers hide domain-specific and generic CSS selectors using
constructed adopted stylesheets, including under strict page style CSP, while
preserving the page policy and its own stylesheets. They observe class/id changes
and newly inserted nodes. Disabling protection disconnects the
observer and removes its sheet. Cosmetic native callbacks are held in private
closures and expose no privileged global binding. Cosmetic/scriptlet code runs
only in direct HTTP(S) documents. Scriptlets use the bundled upstream resources,
with required dependencies and the upstream `scriptletGlobals` lexical state.

The resource bundle is regenerated and verified using:

```sh
python3 scripts/browser/update-blocker-resources.py --check
python3 crates/engines/chromium-host/chromium/tests/blocking_regressions.py \
  'target/chromium/Browser Engine.app/Contents/MacOS/tilo-chromium-host'
```

The committed bundle includes pinned source hashes, licenses and provenance in
`crates/engines/chromium-blocker/resources/`. It has 214 resources. The
parameterized `click2load.html` redirect is unsupported; 34 upstream trusted-only
resources retain permission mask 1 and cannot be invoked by ordinary lists.
This is not a claim of complete uBlock Origin compatibility: procedural cosmetic
actions are not executed, generic class/id collection is bounded, and the initial
cosmetic/scriptlet configuration may arrive after parser scripts in a new renderer.
The separate custom `scripts` command has verified document-start behavior.

The packaged nesting regression is separate from standalone runtime checks:

```sh
python3 crates/engines/chromium-host/chromium/tests/nested_bundle.py \
  'target/browser-package/Browser.app/Contents/Frameworks/Browser Engine.app/Contents/MacOS/tilo-chromium-host'
```

It requires the nested location and verifies initialization, local HTTP navigation,
frame delivery, and clean shutdown using the packaged executable.

## Native navigation receipt regression

The checks live in `tests/navigation.py` and `tests/first_page_history.py`,
run against the host as `t test chromium-host` runs them:

```sh
python3 tests/navigation.py target/chromium/tilo-chromium-host
python3 tests/first_page_history.py target/chromium/tilo-chromium-host
```

On Linux this builds the pinned, digest-verified engine with the maintained host
helper and drives the real Browser's registered actions against an isolated local
HTTP fixture. It verifies trusted fragment-link Back/Forward receipts, one durable
history visit per completion, a concrete refused-connection failure, and recovery
followed by the same history route. Chromium runs unprivileged with its sandbox
enabled. A fixture supervisor reaps its descendants before the ordinary isolated
test profile is removed. Missing engine dependencies or observations fail the run.
`--host PATH` selects an existing runtime's exact executable and reports its
SHA256 while preserving the same unprivileged supervisor and sandbox. The
fixture also checks startup navigation ownership, redirects, repeated URLs,
explicit internal-URL rejection at the Browser boundary, and native-engine
blank/canonical URL, cancellation/recovery, history refusal, and renderer
termination followed by Reload.

## Several actors, end to end

```sh
python3 tests/page_actions.py PATH
```

Drives the real Browser's registered page actions against an engine host that
is already built (`PATH` is its executable) and a form fixture on the
loopback, as the host runs them for actors it admitted: two named agents
answer one form at once through `fill-page-form`, the second waiting its turn
and being told what the first did; a review reads who set each field
(`read-page-fields`) and the tab's record (`read-page-record`); words are
found by line (`find-page-text`) and read on from (`read-page` with `from`);
and the form is sent, completing on the page it opened, where the fixture
says what the site received. It runs on Linux and macOS, starts no supervisor
and builds no engine. It is the real Browser, so it runs only inside the test
environment: started through `cargo run` it would browse with the profile of
whoever runs it, and it refuses to.

## Extensions and tabs

Chromium finds an extension's tabs through the tab strips of its own windows.
Every page here is an offscreen (Alloy-style) browser no window holds, so
`chrome.tabs.query` and `chrome.windows.getAll` find nothing, `scripting` and
`tabs.sendMessage` find no tab by its id, and a toolbar click has nowhere to
come from. Content scripts, declarative network rules and messages from
content scripts (with `sender.tab`) work without help.

`src/extension_tabs.h` answers the rest from the host's own tabs:

- `src/extension_tabs.js` runs in each extension's service worker (the Browser
  makes the worker run it first, `extensions.rs` `prepare_tabs`, without
  moving the worker: extensions read their worker's address and load their
  helpers against it) and in its own pages (a document script). It answers
  `tabs`, `windows`, `action.onClicked`, `contextMenus`, `notifications`,
  `omnibox`, the button's look for one tab and `scripting` by asking the
  host at
  `https://extension-bridge.tilo.invalid/`, which the host serves itself. A
  page of the extension is known by its frame's address, its worker by a token
  written into it; a page cannot show either. An extension whose security
  policy lists the only servers its pages may connect to, in its manifest or
  in a page's `<meta>` (password managers do), gets the bridge added to that
  list (`extensions.rs` `policy_with_bridge`), and stays turned on. A failed
  call's callback finds `runtime.lastError` set, as in Chrome.
- Tabs carry the id Chromium's extension APIs know them by, the one in
  `sender.tab.id`, from their first page on: a blank page, an extension's
  own page in a tab and an internal one have it too, and keep it once they
  show a web page. Chromium lists it with each tab's DevTools target to an
  extension that may debug; the Browser's own extension (`extension-manager`)
  may, and the host asks its worker for every tab not yet known at once,
  before an extension is told of one. An extension's own page is listed
  with no tab: it sends that extension a word only the host made, and
  Chromium tells the worker the tab the message came from. An id another
  tab has already is not taken. The page's scripts see its word, so two
  pages of one extension can trade theirs and be taken for each other's
  tab; such an id gives way to the one Chromium lists once the tab shows a
  page it lists with its tab, before any extension asks after that page.
  What the worker answers is about the page a tab showed when the host
  asked: a tab that went on to another page meanwhile is asked again at
  once, and what waited for its id waits for that answer.
- What a tab shows an extension follows Chrome: its address and title with
  `tabs`, a host permission for the site, or a click on the extension's
  button over it (`activeTab`), which also lets it script the page until the
  page navigates. A click gives an extension without `activeTab` nothing.
  The Browser sends an extension's host permissions apart from the sites its
  content scripts run on (`extension_access`, `hosts` and `scriptable`, and
  of those, where they run in frames too, `framed`), and
  no tab API counts the content scripts' sites: as in Chrome, content scripts on every page
  let an extension see no tab's address, script no page and capture none.
- `tabs.detectLanguage` answers the language the page declares, and
  `tabs.getZoom` the page's zoom. `tabs.onZoomChange` fires when a tab's
  zoom changes from its first page on: the Browser zoomed it or another
  page of its site, or it went to a site zoomed otherwise.
- Tab events: `onCreated`, `onUpdated`, `onRemoved`, and on focus
  `onActivated` with `onHighlighted` (the tab alone, being its window's only
  one) and `windows.onFocusChanged`. A tab never moves to another window and
  is never replaced, so `onAttached`, `onDetached`, `onMoved` and
  `onReplaced` never fire.
- `webNavigation` is Chromium's own: its events, `getFrame` and
  `getAllFrames` know each tab by the id the tab APIs give it. Chromium does
  not see a page open a tab here (the Browser opens it), so the host tells
  of it: when the tab the page asked for (a link to a new tab,
  `window.open`) shows its address, it is given the page's tab as
  `openerTabId`, and `webNavigation.onCreatedNavigationTarget` fires to
  extensions with `webNavigation`, after the new tab's first navigation
  events rather than before them. The tab script reads the opening frame's
  id and process from the page's frames, by the frame's address.
- The toolbar button's look for every tab is Chromium's, and so are its
  getters; the script tells the host of each change Chromium accepted. For
  one tab (an ad blocker's count for the page) Chromium finds no tab and
  refuses, so the host keeps the badge, title, popup and state until the
  tab's next document or its close, as Chrome does, and answers for them.
  Either way the host tells the Browser (`extension_action`), for that tab
  alone or for every tab, a tab opened later included, and a new document
  takes back what was set for its tab (`extension_action_reset`). The
  toolbar shows the page's badge, title, icon, popup and state over every
  tab's; a badge colour is taken and not shown, the toolbar's colours being
  the system's. `action.openPopup`, which finds no window here, opens the
  popup over the page in front (`extension_open_popup`).
- `scripting.executeScript` runs in the extension's own world in the page,
  where its content scripts run. Where it has none yet but declares content
  scripts for the page, the script waits up to one and a half seconds for
  Chromium to make it, as their first script runs: AdGuard injects its
  keep-alive on `tabs.onUpdated` as the page starts, before then, and it
  needs their `chrome`. A page that finished loading without it (open before
  the extension came, or left out by `exclude_matches`) gets no wait. Where
  it has none, the host makes a world, in the
  main frame and in each frame of the page's process it injects into
  (`allFrames` reaches those the extension may script: a host permission for
  the frame's address, or `activeTab` for the page's origin), that gets a
  content script's `runtime`, `storage` and `i18n`
  (`src/extension_content.js`), through a binding only that world has:
  messages and ports both ways (`runtime.sendMessage` and `runtime.connect`
  from the script, `tabs.sendMessage` and `tabs.connect` from the
  extension), storage and its `onChanged`. What the script sends reaches
  the extension's worker and its open pages alike, as in Chrome, so a popup
  answers when the worker does not. A port's messages go to the host in
  order, batched while a request is under way, and on from the host to the
  worker or page the same way, so a burst wakes the worker once.
- An offscreen document (`chrome.offscreen`, which MV3 extensions make to
  parse HTML, copy to the clipboard or play sound) is Chromium's own: made,
  found (`hasDocument`, `runtime.getContexts`) and closed as in Chrome, it
  has Chrome's one API there, `runtime`, and asks its worker for whatever
  needs a tab. A message from a script the host runs in a page reaches it
  as well: Chromium keeps the document with no tab, so for an extension
  with the `offscreen` permission the host finds it among the pipe's
  targets and delivers the message there, attached for as long as that
  takes. A port such a script opens does not reach it. Its sound plays
  through Chromium's own output, not the audio bridge, which CEF feeds only
  with its browsers' sound: a governed Browser, which has no audio device,
  plays none of it.
- `scripting.executeScript` reaches the frames an extension names
  (`frameIds`, `documentIds`, `allFrames`) and `tabs.sendMessage` one frame
  (`frameId`, `documentId`), as Bitwarden injects its form filler into each
  frame that asks. Each of them reads the page's script contexts from the
  tab's inspector, one at a time: the frames of a page ask at once, and a
  read that began while another ran would empty what that one had collected
  and lose its own, so a frame that is there would be answered as `No frame
  with id`. A message reaches the frame's content scripts, or the
  extension's own page in the frame, as Evernote Web Clipper answers the
  panel it shows in the page. A message that names no frame reaches every
  frame the extension has a world in, as in Chrome, so a password manager's
  script in a login frame or a translator's in each frame hears it: the
  first reply answers it, nothing does once every frame heard it and none
  replied, and no receiver when none listens. It asks no frame its id, and
  of the frames other sites' processes render it attaches only to those the
  extension may have a world in: its own page, a page its content scripts
  match where they run in frames too (`framed`, their `all_frames`), or one
  the host met its world in before; another site's frame without one, as
  every frame is to scripts that run in the main frame alone, costs no
  session. Chromium knows a frame and
  its document by ids the inspector does not show, so the host asks the
  extension's world
  in the frame (or its page there) over a port only the tab script answers
  (`sender.frameId`, `sender.documentId`): a port, because an extension
  page without the tab script that answers every message itself cannot
  answer it first. A frame's id lasts as long as the frame, its document's
  as long as the document. A frame another site's process renders is a
  target of its own, which the host attaches to on the pipe for as long as
  the call takes, and only when the frames named are not all in the page's
  own process; a frame named that the host met before on a target of its
  own is the only one attached to, so each message to an extension's panel
  costs one session. The pipe carries a script whole, up to 16 MiB.
  `allFrames` passes over a frame the script cannot run in, as Chrome does:
  the extension's own page, and one that went to another site's page the
  extension's content scripts do not match, which keeps its id but has no
  world of the extension in its new process. A frame the extension has no
  world in cannot say which it is, so the host reads the frames Chromium
  lists for the tab (`webNavigation.getAllFrames`, through the Browser's own
  extension) and places each under its parent, by its id where known, else
  by its address in the page's order; the same list names the document of
  a frame no world told of, so every result carries its `documentId`, as in
  Chrome. The list is read while the script runs, once per document. Another
  site's frame the extension has no world in gets none: the host keeps no
  session to it for the world's messages.
- A worker that asks for the last focused window before the person focused
  a page (it starts with the engine) gets the first page's, as in Chrome. A
  tab an extension was told of while the host could not learn its id among
  Chromium's (the Browser's own extension did not start) keeps answering to
  the id it was told.
- `tabs.connect` also reaches an extension's declared content scripts,
  which Chromium cannot find by a tab it does not know: the host gives their
  world what a port needs, through the same binding.
- The worker tells the host of storage changes while such worlds exist, so
  they hear of a change made anywhere; once none is left the host says so
  and the worker stops listening, and is not woken for changes again.
- An extension added while a page is open and running its script there, as
  High Contrast and dark modes do once installed, follows the settings
  changed in its popup; a shortcut a content script takes counts each press,
  on macOS too, where the host stamps the keys it forwards with their time.
  `tests/site_extensions.py` covers both.
- `tabs.captureVisibleTab` encodes the frame the host last painted of the
  tab, PNG or JPEG at the quality asked for (90 by default), off the UI
  thread. As in Chrome it needs a click on the extension's button over the
  tab (`activeTab`) or a host permission for every site (`<all_urls>`), and answers each
  extension at most twice a second. A hidden tab has no frame to capture.
- `contextMenus` items are kept by the host (`src/extension_menus.h`) and
  shown in the page's menu where their contexts (page, selection, link,
  image, video, audio, editable, frame) and URL patterns say, after the
  page's own items, each extension's set apart: checkbox and radio items
  with their check marks, an item with items under it as a submenu, a
  disabled one greyed. Items for the toolbar button (`action`, `all`) go to
  the Browser as `extension_menu` events whenever they change, and to each
  tab as it opens; the Browser shows them in the button's menu and names a
  choice with `extension_menu_action`. Choosing one fires
  `contextMenus.onClicked` with Chrome's info and the tab, and grants
  `activeTab`. The items and their checked state are kept in the profile
  (`Extension Menus.json`, never for a private window), since an extension
  makes them once, when installed. Unlike Chrome, the page menu does not
  gather an extension's items under its name.
- Keyboard shortcuts (`commands`): the Browser tells the host each
  extension's manifest `commands` with its access, in the order the
  extensions were installed, and `src/extension_commands.h` gives each
  command the key suggested for the platform as Chrome does: Ctrl or Alt
  (Command or MacCtrl on macOS), maybe Shift, and one key, never Ctrl with
  Alt; at most four an extension; a key two extensions suggest stays with the
  first; and none the Browser keeps for itself (Find, bookmark, reload, the
  address, its tab keys), which it answers before a page sees them. A key
  the Browser forwards into a page is looked up first: a command's runs it
  and the page gets neither its press nor its release. A named command fires
  `commands.onCommand` with the tab, waking the worker, and grants
  `activeTab`; the button's own (`_execute_action`, or MV2's
  `_execute_browser_action`) asks the Browser to act as a click on the
  button (`extension_execute_action`), which opens its popup or fires
  `action.onClicked`. `commands.getAll` lists the button's command first,
  then the rest by name, each with its key as Chrome shows it ("Ctrl+Shift+Y"
  on Linux) or none, and its description localized. The list of keys the
  Browser keeps is `src/browser_keeps.inc`, and the Browser's own test
  (`browser_window.rs`) presses every key a command could hold through its
  key handling and fails when what it answers and the list differ. In an
  extension's popup or side panel a command's key runs it over the page the
  panel is for, as Chrome's keys belong to the window: the button's own key
  pressed in its open popup closes it. The host tells the Browser which keys
  the commands hold (`extension_shortcuts`), so while its address has the
  keyboard the Browser hands such a key to the host (`extension_command_key`)
  after its own keys and before the field sees it.
- `notifications` are kept by the host (`src/extension_notifications.h`),
  which checks them as Chrome does (a type, an icon, a title and a message;
  a progress from 0 to 100 only for a progress notification; at most two
  buttons) and answers `update`, `clear` and `getAll`. The Browser is told
  of each change through the page used last (`extension_notification`) and
  shows it as its own notification, named for the extension
  (`extension_notices.rs`); a change by `update` (a download's progress)
  shows without a sound, as does one the extension made `silent`. The person choosing it or one of its buttons
  comes back as `extension_notification_chosen`: the worker, woken if it
  sleeps, hears `onClicked` or `onButtonClicked`, then `onClosed` by the
  person, since Tilo takes a chosen notification away; `clear` is heard as
  `onClosed` not by the person.
- `chrome.permissions` (`src/extension_permissions.h`): Chromium asks the
  person for an extension's optional access in a dialog of its own window,
  and answers "Could not find an active window." here. The Browser tells
  the host what each extension's manifest offers for later
  (`optional_permissions`, `optional_host_permissions`) and what of it the
  person granted (`extension_grants`); `request`, made in answer to
  something the person did and only for what the manifest offers, asks the
  Browser (`extension_permission_request`), which asks the person in its
  shared prompt, granting at once what Chrome asks nobody about, and
  answers (`extension_permission_decision`). What the extension holds then
  counts for its tabs, scripting, capture and menu items at once, it hears
  of it (`onAdded`, `onRemoved`) in its worker and pages, and the Browser
  keeps it with the extension (`extension_permissions`). `contains`,
  `getAll` and `remove` (never of what the manifest requires) answer from
  the same. An API Chromium itself gives only an extension that holds it
  in Chromium's own records (`chrome.bookmarks`) stays missing when the
  person grants it here: what the host answers follows the grant, and the
  tab script gives `chrome.identity` to an extension that may ask for it
  later, which signs in once granted. The person sees what they granted in
  the extension's Library row and revokes it there or through its resource
  (`revoke-extension-access`): the Browser sends `extension_grants` without
  it, which holds at once, and the extension hears of what it lost
  (`onRemoved`). A question whose tab closes unanswered, its popup or the
  window's page, is answered no, so the extension may ask again, and the
  windows' pages hear `extension_permission_closed` with its `request`, so
  a window still showing it takes it away.
- `downloads.download` goes through the Browser's own downloads
  (`src/capabilities.h`): Chromium cancels a download an extension starts
  on none of its windows' tabs, so the host starts it on the page the call
  came from or the one in front, and the person is asked as for any
  download, which also answers `saveAs`. The extension gets the download's
  id once it started (the first download on that page from the address it
  asked for), and it is saved under the last part of `filename`, in a
  folder of its own like every download here. An address is a web one,
  `data:` or a blob of the extension's own pages; a request body or headers
  of its own are refused. Everything else (`search`, `pause`, `resume`,
  `cancel`, `erase`, `onCreated`, `onChanged`) is Chromium's, which sees
  every download of the profile. `open` and `show` ask the Browser showing
  the page (`extension_download_open`), which opens a complete download, or
  shows it in its folder, as its own Open and Show in Files do; `open`
  needs `downloads.open` and, as in Chrome, the person's click or key in
  the extension's page, or on its button, menu item or shortcut, in the
  last five seconds. A page of the extension in a frame of a web page
  counts a click or key in that frame, not one elsewhere on the page (the
  focused frame, or one it is in, is the extension's), and so does
  `sidePanel.open`.
- The address's keyword (`omnibox`): the Browser reads each extension's
  manifest `omnibox.keyword`, and what the person types after it and a
  space, in the window's bar or the window's own address field, is the
  extension's (`extension_omnibox`): the host fires `onInputStarted`, then
  `onInputChanged` for each change with the request its suggestions answer,
  and `onInputCancelled` when the person leaves, waking the worker. What the
  extension suggests for the latest change (`extension_omnibox_suggestions`)
  and its default suggestion (`extension_omnibox_default`, `%s` access
  for what is typed) go to the page's tab, and the Browser lists them, plain,
  under the address, the default first. Enter, or a suggestion chosen, fires
  `onInputEntered` with its text and `currentTab`, makes that window the
  extension's current one and grants `activeTab`, as Chrome does; the
  extension sends the page where it says (`tabs.update`). The extension's
  resource offers the same as `send-to-extension`, for scripts and agents.
- Side panels (`sidePanel`): Chromium keeps an extension's options, for
  every tab and for one, and how a click on its button treats the panel
  (`setPanelBehavior`), and answers for them; it finds no window to show a
  panel in. The script asks the host (`sidePanel.show`), which asks the
  Browser (`extension_side_panel`) to show the page the options name beside
  the tab's page, where the Browser lays it out at the window's trailing
  edge, never over the page. `sidePanel.open` needs a gesture, as in
  Chrome: it runs from a listener of something the person did (a click, a
  keyboard shortcut, a menu item) while it runs, or from the extension's own
  page the person used; the host also refuses one more than five seconds
  after the person's last act for the extension. A click on its button
  opens or closes the panel instead of reaching the extension when it asked
  for that (`openPanelOnActionClick`) and its button has no popup, as in
  Chrome; the worker wakes for the click and answers which page.
  `setOptions` reaches the panel where it shows (another page, or closed
  once turned off for the tab) and `sidePanel.close` closes it. The person
  opens a panel from the Browser too (`extension_side_panel`, the page the
  extension names for the tab). The panel is a panel tab, as a popup is: no
  tab to the extension, its window the page beside it. The Browser marks it
  as the extension's side panel (`extension_panel` with `side_panel`), and the
  first of the extension's pages it shows fires `sidePanel.onOpened`, its
  closing `sidePanel.onClosed`, each with Chrome's `windowId`, `tabId` (both
  the page's tab, each tab being a window of its own here) and the `path` of
  the page it showed; another page in the open panel keeps it open. The
  person drags the edge between the page and the panel, or steps it from the
  keyboard or assistive technology, between a utility panel's width and a
  readable column's, leaving the page a readable column, and each
  extension's panel keeps its width on the device.
- A call from an extension's page is a request the page cancels as it
  closes, where Chrome has sent it already. A popup that acts and closes at
  once (`tabs.reload(id); window.close()`, as Privacy Badger's "Disable for
  this site" and uBlock Origin Lite's element zapper do) closes once its
  calls are answered, or after two seconds.
- Network rules (`declarativeNetRequest`) block and redirect in the
  Browser's tabs, but Chromium counts what they did there for no tab (its
  rules see the tab id -1), so it shows no count on an ad blocker's button
  and answers for no tab. The Browser's own extension sees each request a
  rule blocked, or redirected to an extension's file, by the tab webRequest
  reports it for, and tells the host (`requests.acted`, with a token the
  Browser writes beside its worker, `extensions.rs` `write_manager`). The
  host (`src/action_counts.h`) keeps them for the page each tab shows, from
  when it began loading, and counts each for the extensions whose button
  shows the page's count (`setExtensionActionOptions` with
  `displayActionCountAsBadgeText`, as uBlock Origin Lite asks). A redirect
  to a file by its extension's id counts for that extension; any other
  request counts for the one extension with network rules, or else for each
  whose own rules match it (`testMatchOutcome`, which Chromium offers here,
  every extension being unpacked to it). An extension that starts showing
  the count on a page, as its setting turns it on or as its first call
  waits for the Browser to say whose worker it is, counts what its rules
  did there so far, as Chrome does. The count reaches the Browser as
  the page's badge for that tab (`extension_action`), under text the
  extension set for the page; it changes as the extension says
  (`tabUpdate`) and goes with the page. The toolbar shows no badge for
  Chromium's placeholder for every tab. `getMatchedRules({tabId})` answers
  an extension with `declarativeNetRequestFeedback`, or `activeTab` granted
  on the tab, with its rules that blocked or redirected requests of the
  page; `onRuleMatchedDebug` reports what Chromium reports, tab id -1.
  Rules that only change a request (headers, an upgrade to https) and a
  blocked page itself are not counted.
- A rule's redirect to an extension's file at its address for the session
  (`use_dynamic_url`, as uBlock Origin Lite's stand-ins for ad and
  analytics scripts are) runs in the page. Chromium answers that address
  with a redirect to the extension's own and allows the file there because
  it remembers where the request came from; CEF starts each redirected
  request anew and Chromium forgets, so it would refuse the file. The host
  (`src/extension_standins.h`) answers that second request itself, with the
  file from where Chromium says the extension is
  (`Extensions.getExtensions`), when the extension's manifest makes it web
  accessible to the page that asked.
- An extension signs in to its service with `identity.launchWebAuthFlow`.
  Chrome shows the page in a window of its own; here the host asks the
  Browser to show it in a panel over the page in front
  (`extension_sign_in`), as a popup shows, under the name of the site it is
  on. The extension's own page that asked (its settings, its popup) goes on
  beneath it, so its call hears the outcome, and shows again once the
  sign-in page closes. The Browser marks the panel's tab as that sign-in's
  (`extension_sign_in_panel`), and the host watches where it goes
  (`src/extension_sign_in.h`): once the page goes to the extension's own
  address, `https://<id>.chromiumapp.org/`, by a redirect, a link or a
  script, the navigation is turned away, the call ends with that address
  and the panel closes. Closing the panel turns the sign-in down ("The user
  did not approve access.", as in Chrome), and so does a second sign-in of
  the same extension for the first. A sign-in that may not ask the person
  (`interactive` false) is loaded out of sight in a tab of its own, as
  Chrome loads it: the site sending the person straight back ends it with
  the address; its page loading without doing so ends it as needing them
  ("User interaction required."), or with `abortOnLoadForNonInteractive`
  false, for a site whose script sends them back later, its time running
  out (`timeoutMsForNonInteractive`, a minute at most). The extension asks
  for the outcome in turns the host holds 20 seconds each, and calls
  Chromium between them, which keeps its worker awake as Chrome keeps it
  awake during the call.
  `getRedirectURL` names the extension's address; `getAuthToken`, which
  signs in with the Browser's own Google account, answers that no one is
  signed in.
- A click or a tab event reaches a worker through the DevTools pipe, which
  wakes it if it sleeps; the host attaches only while it delivers, so an idle
  worker still sleeps. A worker tells the host all it listens for once its
  first script has run. Until it has (it starts with the engine, or as it is
  added, and may ask before the Browser has said whose worker it is), the tab
  events it may want are kept for it, for up to thirty seconds, and it hears
  those it listens for then: a page that loads as the Browser starts is one
  its extensions hear of, as in Chrome. `tests/extension_tabs.py` covers each
  of these.

## Remaining integration work

- Extensions' side panels show beside the page they were opened for, one at a
  time per window; `sidePanel.onOpened` and `onClosed` always name the tab,
  also for a panel the extension opened for the whole window. Extensions'
  keyboard shortcuts run while a page, a popup, a side panel or the Browser's
  address has the keyboard, but not while the address is the Tilo window
  bar's location, which the desktop draws; the suggested keys are the ones
  given (there is no page to change them), and `global` shortcuts work only
  in the Browser. On macOS a shortcut with
  Option (Alt) and no Command or Control does not run: the Browser forwards
  the character Option types ("˚" for Option+K), not the key. A keyword's
  Enter always goes to the current tab (no Alt+Enter for a new one), and its
  suggestions cannot be deleted (`onDeleteSuggestion`). Their context menu
  items show no checkmark and no submenu, and appear only in a page's menu,
  not the toolbar button's.
- `tabs.setZoom` is not offered: the Browser owns a page's zoom.
- An extension's notification shows the Browser's icon, not its own or its
  image, and a notification the person dismisses without choosing it stays
  in `getAll` until the extension clears it: Tilo's notification service
  says nothing of a dismissal.
- A rule's redirect of a frame (not a script or image) to an extension's
  file at its address for the session is still refused.
- CPU BGRA transport is implemented; shared GPU texture import is not.
- `clear_data` currently clears cookies, HTTP cache and HTTP authentication.
  Other site storage, including IndexedDB/localStorage/service workers, needs
  the full clear-data integration.
- Keyboard input covers single UTF-16 characters, common named keys and input
  method compositions, with macOS native and Linux X11 key mappings from the
  key's physical place. Outside a composition the input method is placed by
  the focused field's first line, not its caret: CEF reports a caret only for
  composed text. A field in a frame of another site has no box, and its
  candidates open at the view's corner until the composition reports its own.
- The isolated Linux ARM64 native navigation receipt regression is verified.
  Packaged hardware acceptance and macOS release signing/notarization remain separate checks.
