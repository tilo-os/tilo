# Several actors in one web page

A web page in Browser can be worked in by more than one actor at a time: two
agents, an agent on another device, a person typing while an agent fills the
rest, a person reviewing what agents filled. This page says how that holds
together, what each actor is told, and what is not built yet.

The engine's side of it is specified in
[`crates/engines/chromium-host/chromium/README.md`](../../crates/engines/chromium-host/chromium/README.md)
("Several actors in one tab"); this page is the model around it.

## Where a page lives

Each Browser window has its own page engine on one device. Opening Browser
elsewhere starts a separate window. Two readers can scroll, fill forms and
follow links independently. The site may still sync its own data when both
readers are signed into the same account.

**Open here** opens a web address on another of the person's devices.
**Watch live** follows a particular shared window. It draws a masked display
list and takes no input. Actions on the original page go through the published
action API under the caller's permissions. Watching grants no authority to
issue them. See [Other devices](#other-devices).

## Actors

An actor is whoever the action system admitted the invocation for: a person,
an agent, an app, a bot. Browser passes the engine a name for that invoker
with each page action. The engine keeps nothing else about identity and
decides nothing by it; who may act is decided before the action reaches it.

The action system supplies the agent identity. Each signed agent has its
own cursor in each page. Two connections of the same agent use that actor's
cursor. The shell identifies an admitted program by its verified executable
and seat. An agent on a peer connection needs the matching workspace
identity and a current grant. A live view gives it no permission to act.

A verified source device can appear beside the actor. A named agent
certificate proves the agent identity alone. When the connection supplies
no attested physical device, the device fields stay empty. Treat an empty
device name as unspecified. Never use an agent's display name, a supplied
argument or the signing key of an agent as the name of a computer.

The source and destination make separate decisions. A program connecting
through a desktop agent socket must be admitted on that desktop. A relay
using a ticketed login speaks for its enrolled agent. An MCP client label
cannot choose another grant. The destination checks the signed identity
against its workspace agent roster on the live connection. A viewer can
watch a page without any of these grants.

On a newly joined computer, open a local `tilo mcp` session in the
workspace first. Initialize it and list the workspace. Check **Workspace
settings → Agents → Review access** on the computer hosting the page.
Once that workspace lists the enrolled agent, its client can use
`tilo-runtime --connect --device <device> --workspace <workspace>` to
request the page there. A device login alone grants no access to the
host's pages.

On a local program's card, **Stop** ends the selected session.
**Revoke access** withdraws this desktop's approval of that executable
and ends the sessions it serves for the program. A connection originating
elsewhere has its own approval. To remove the agent from the workspace,
use **Workspace settings → Agents** and confirm its removal.

Typing at the device running the window is direct page input. The engine
distinguishes that input from an actor's actions. A live viewer has no
keyboard or pointer control of the page.

## What the tab guarantees

**Actions take turns.** Each window runs one page operation at a time.
The queue is bounded. It orders work without merging edits. If two agents
successfully fill the same field, the last input wins. Two clicks can both
take effect. Scrolls start from the position the previous operation left.
After navigation a stale element reference can be refused. Read the current
page before deciding whether to act again.

A pending receipt alone gives no proof about what changed. Check the
original invocation from the same admitted execution and inspect the
resulting page before considering a retry. A lost response to a click can
mean that the site already acted on it.

**Each actor reads its own changes.** "What changed since I last looked" is
kept per actor. One agent's read never takes a change away from another.

**Reading and changing a page are separate permissions.** With reading
alone an agent can inspect the outline, changes, fields and activity
through `read_page`, `read_page_changes`, `read_page_fields` and
`read_page_record`. The window checks the actual operation before it
reaches the engine. Clicking, entering text, navigating and raw
`ask_page` calls require more authority. A permission to change a page
cannot override a refusal to read it. A system question still needs
its own decision.

**An actor is told what the others did.** The page an agent acts on next may
not be the page it read. Every answer to a named actor carries what the
other actors did in the tab since that actor last heard from it, once. An
agent learns the tab moved under it from the answer it was waiting for
anyway.

**Each engine has a live record.** Use `read_page_record` on the exact
Page for the sequence, actor, operation, target and outcome. Start with
`data.entries` and continue from `data.next` while `data.more` is true.
Use `read_page_fields` for what the document holds now. The field's
`set.seq` identifies the corresponding action. Reading the record or the
fields adds no action.

**Attribution follows the action.** The window keeps the admitted invoker
with each in-flight request. When the engine answers, the window associates
that invoker with the returned action sequence. It retains at most 1,000
associations for that engine. The sequence and engine actor handle must
agree. An unrecognized handle or a missing association yields
`device_unknown`. A later run of the same actor cannot relabel an old
entry.

**Page activity belongs to the window.** On an ordinary page, Browser
stores up to 1,000 matching operation summaries in the device-local Page
resource. It keeps the actor, any verified device, target, time and outcome.
It leaves typed text, choices, URLs and diagnostic messages out of these
summaries. Closing the window removes its local Page. Browsing history and
saved bookmarks have separate readers and lifetimes.

Private pages are for the person at the originating window. They add no
Page activity summaries. Agents cannot enumerate their titles, read their
records or use their page actions, even with a known window number and Page
ID. A generic shared-layout label can still identify Browser.

**What a person types is in the record.** Direct input is no action, and no
answer carries it: the engine sets it down and says so, and the window
writes it in its place among the actions, as the person's. It is one entry
to a burst of editing one field, which ends when the person stops for a
moment, leaves the field or an action begins. The entry names the field as
an action's entry does and holds what the field then held. An agent's own
keys and clicks stay that agent's action and are not set down twice. Of what
was written into a secret field, typed or by an action, the record keeps
that the field was set and nothing of what was written: a password, a card
number or security code, a one-time code. The engine watches a document from
when it is first read or operated, which the window's own read of a loaded
page's forms does, so what was typed before that is not in the record.

**What was held is in the record.** A window an agent operates holds what
its page is about to send until the person allows it
([hosted Browser](../hosted-browser.md)): a form submission, a request with
data, a download. That is no action either, and the record says it all the
same, so a reviewer reads that a submission waited, whose action reached it
and who let it leave. The engine sets down that something waits (`how` is
`hold` and `action` what waits: `submit`, `request` or `download`), under
the actor whose action was running when the page reached it and under nobody
when the page sent it on its own. The entry names the page, the origin it
would go to and its method there, and of a download the file's name. When
the hold ends the engine sets down how: `allow` when it was let leave, `keep`
when the page was kept as it is, `drop` when nobody answered, `too_many` when
it was turned away at once, `gone` when the page it was held on went away.
Who answered the engine cannot know, so the window says it with its answer. It is the
person when their allow ran again the invocation that reached the hold: that
invocation is its actor's, whom the held entry already names, and only the
person's own answer runs it a second time. It is whoever the action system
admitted `let_leave` for, the person at the
window when it names nobody. It is nobody when the window dropped the hold
at its own deadline, and when it turned it away at once. The window asks the
person about eight departures at a time: one more is dropped at once, and
the action whose run reached it is told why, so a page that posts in a loop
never has more than those paused and no request waits on questions the
person has not seen. Every hold ends: the engine drops one no app answers at
a deadline of its own, a little after the window's, so nothing a page was
about to send stays paused for good. A hold also ends when the tab shows
another page: what was held has no page to leave from, and a submission
allowed late would leave from a page the person never saw it on, so the
engine drops it and the record names the page it was held on. The action
whose run reached a hold that ended without leaving is not run again when
the person's allow comes after all: it is told that nothing left. An entry
that comes while an action runs takes its
place after that action's own, as typing does. Neither entry carries what
was about to leave: no request's body, no field's value and no secret.

**A page's file chooser is the person's.** A file input a person clicks opens
the system's own picker, and the page is answered with exactly what they
picked there, or told that nothing was chosen. The chooser is no action of
the window: nothing an agent does answers it or reads what was picked, and a
window an agent operates opens no picker at all. An agent gives a page files
by naming them through `fill-page-files`, which checks each. Whose chooser it
is goes by whose click or key the page heard last: the person's own, or an
action's.

**A server's sign-in is asked of the person.** A page behind a server's
password is held by the engine until it is answered, and the window asks in
the system's one password prompt, over the page. The prompt names the origin
that asks, in full; what the server calls itself is shown as the server's own
words and never as who asks, and a password that would cross the network
unprotected is said to. Only the tab's own document and what it loads from
its own origin can ask: a challenge for something a page loads from another
site is cancelled, so no site can raise a prompt that looks like another's.
The same question is a row of the window with two actions, to answer and to
cancel, so a person, a screen reader and an agent answer the one question the
request waits on. The password is a secret throughout: it is in no row, no
answer and no printed command, the tab's record keeps only that one was sent,
and an agent that would give one asks the person first, as for any secret it
gives a page. What a person typed stays in the prompt until it is sent. The
question is asked once: the requests of a page that wait on it are answered
together, and one whose challenge comes back only after the answer is
answered the same way, for which the engine keeps that answer until the tab's
next document and gives it to no other question. The
question ends with its page, its tab or its time, and no challenge is ever
left to the engine's own window.

## Reading

Acting on a page starts with reading it, and reading is where an agent's time
and tokens go. Three rules keep it honest and cheap.

- **A paragraph is read whole.** The page's own words are what a reader came
  for. Names and values stay short; prose does not, and text too long for one
  line goes on in the next rather than being cut.
- **A long page is read on, not re-read.** One read carries a bounded part and
  says the line to read on from. Lines keep their numbers while the page does
  not change, so nothing is skipped and nothing is read twice.
- **Words are found by searching.** A search answers with the lines that hold
  the words and their numbers, and a read starts from one of them. Finding an
  element by role and name stays what it was: for controls and headings.

A search reads what the outline reads. What the outline hides, such as the
value of a secret, a search does not find.

A read follows the tree a person sees. A component is read as what it shows:
its own tree where it has one, what the page handed it where the component
shows that, and an element with no box of its own is read through to what it
holds. Only what is not laid out stays out. Finding, searching and the review
read the same tree, and an element inside a component is acted on like any
other. A component that keeps its tree closed cannot be read; it is listed in
a line that says so, never left out silently. Code is read as code, with its
lines kept.

A page is waited for by what it says. A wait may name words the page must
say, and words it must no longer say, such as a spinner's. It ends when a
read of the page says so or when its time is up, and answers which it was,
with the line that says the words. Without words a wait ends when the page
has loaded and stopped changing, which a page that only shows "Loading..."
while a timer runs has done long before what it loads arrives; so a wait for
words never answers that the page settled.

A frame is its own document, of the page's site or of another. The page's
read shows what the frames it shows hold, under the line that lists each,
and a frame is read whole by its number. A frame keeps its number while
frames around it come and go, and an element read in a frame is acted on in
that frame, so a consent question a site shows in a frame of another site
is read and answered like any other. The frame's document is read in the
frame's own process; nothing reaches into it from the page around it.

The reader view reads an article by the text its blocks hold, so an essay
set in a table or run on in one block is an article too. It copies what a
component shows, so a code example in a documentation page reads as its code.

## Review

A form several actors filled is reviewed by its fields, not by an account of
the work. The review read lists every field with what it holds **now**, read
from the page itself, and who set that value:

- an actor's action, by actor and the action's place in the record, and
  by the device the actor worked from when that is not the device that
  runs the page (`device` and `device_name`, as the record keeps them with
  that action), or `device_unknown` where the record says so of that action,
  and where it keeps no such action and the window no longer remembers the
  actor;
- direct input into the page;
- the page's own script;
- nothing, for a field no one set since the page was first read.

A field that no longer holds what was set says so. This is the property a
review needs: an agent's claim that it entered a passport number is not
evidence; the field holding that number, set by that agent's action and
unchanged since, is. Secrets are reviewed by who set them and their length.

Attribution is by time and has two stated limits. An action opens a short
window its own input lands in, so direct input in the moment after an action
is read as that action's. Tracking starts when the document is first read or
operated, so earlier typing carries no attribution.

**Reviewing work in Browser.** Open **Page activity** from the page menu
to see the operation, caller, available device information, target and
outcome. **Back to page** returns to the live document. An empty list means
there are no recorded steps for this window. Check the actual form before
submitting it. A previous fill can have been replaced by another actor or
a site script.

An authorized caller can use `read_page_fields` on the same page and
`show_page_field` to inspect a particular element. Both use that page's
current document. A caller with several Browser windows can address the
exact Page ID. The directory may contain pages from multiple windows.
For an unpinned page action the resolver looks up the live window offering
that exact action before dispatch. An explicit provider stays pinned.
An ambiguous offer requires the caller to choose a window.

A reviewer on another device sees the tab as its page. While a device shows
the window, the Browser hands its session the page as a display list (the
paint stream), which travels the workspace's live session and is drawn by the
device that shows it: no picture of the window is captured. A window that
protects itself from capture hands over no page. The review read and the
record are what say who set what; the page is what the window shows.

**What the watching device draws.** The page is captured as the engine's
layout: every box, and every line of text in the box the engine laid it out
in. The watching device sets each line in that box with its own text stack,
so a line breaks where the engine broke it whatever face the device has. It
sets the line in the first family of the page's list it has, or in one drawn
with the same measures (a page that asks for Times New Roman is set in
Liberation Serif where that is what is installed, which is the face the
engine itself picks there), and otherwise in its own face of the same class:
serif, sans or fixed-width. The class is the list's generic family or what a
named face is known to be; a page that names no face is set by the engine in
its standard one, a serif. What a list asks for is not always what its
engine set: a machine without the face sets another, and a face the page
brought itself is of a class no name tells. So the sharing device asks the
engine which generic family it sets each list like, measured in the page's
frame in a world the page's scripts do not share, once for each list of a
document and again while the page still loads faces. Where the engine set a
list in another class than it asks for, the list is carried as the faces of
it no name tells the class of, then the class the engine set. A page is not
handed over while the engine has still to say this of a list its text is
set in, so no page arrives in one face to arrive again in another; an
engine that predates the ask, or does not answer within three seconds,
leaves each list as its page computed it. What the engine says of a list
is put on the page as it is handed over, and what it says a field shows
into the capture it already gave, which is converted again: the page is not
captured again for either, so a page's first hand-over costs its engine one
capture. The engine is asked for no capture while it is still to answer,
since behind a capture its answer would wait as long as the capture takes.
The files of a page's own faces are not carried. A line is fitted to its box's
width, drawn narrower rather than run into what follows it. A zoomed page is
laid out larger than its styles say, by a factor its root element gives, and
every length a style gives (a text's size, a border, a radius) is carried at
the size the engine drew it. A line the page draws on text, under it or
through it, is carried as a line.

**A form as its person sees it.** A layout snapshot does not carry what the
engine's own theme paints of a control, nor what a field shows where that is
not what it holds. Both reach the watching device as items it already draws
(a fill, a border, a vector drawing, text), made by the sharing device from
what the snapshot says of each control, so a watching device on an older
build draws them too:

- what a field holds, in the room the field has for it: at its own width,
  from the side the field aligns it to, cut with an ellipsis where it is
  longer than the field;
- a date, a time and a number as the engine words them for whoever reads the
  page ("03/01/2027", not the "2027-03-01" the field holds; "mm/dd/yyyy"
  where none is set), and the words on a button the page gave none. Only the
  engine can say these: the sharing device asks it for what such a field
  shows whenever the field holds something new, and the field is drawn empty
  until it has said. An engine that predates the ask leaves the field drawn
  with what it holds;
- the option a select shows, with the mark that says it opens, and the
  picker mark of a date or a time;
- a checkbox and a radio button as the theme draws them: a grey ring while
  empty, the page's accent and a tick or a dot once chosen;
- a slider's groove and its thumb where the value puts it, and a colour's
  swatch;
- a field, a select and a button the page left unstyled, with the theme's
  hairline and small radius rather than the border their style computes to;
  a fieldset's border, which starts halfway down its legend and is not drawn
  behind it;
- the hint of an empty field, in the hint's grey; a disabled control in the
  dimmed colours the engine computes for it;
- the ring the engine draws around the field being edited, which is how a
  reviewer tells where an agent is working, and any outline a page draws.

**A secret is never carried.** Of a password field, a field that was one (a
page that shows a password on request turns it into plain text), a field
the page says holds a card's number or security code, a password or a
one-time code, and one the page draws as dots, the watching device is sent a
dot for each character and no character: the same fields the tab's record
keeps the content of to itself. The engine is never asked what such a field
shows.

The tile that draws the page on another device names its text, each run
where it is drawn, for a reader who cannot see it; it takes no input.

**Whose page it is.** One Browser process serves every Browser window of a
workspace. Each window has its own engine, its own connection to the
session and its own share: what the session asks of one window, that it is
watched or no longer watched, is that window's alone, and what a window
queues of its page leaves on its own connection and no other. The first
window's connection is made by its launcher and names no tab; each later
window's is made by the session and names the tab the window takes. A
window says that it hands its page over in a message that names no window.
The session takes that offer up for the window the connection speaks for:
the tab it gave the connection, else the tab the window names in what it
asks (the `instance` its asks carry, which every window sends with what it
declares for its bar), else the app's only window. It never takes it for
the app's window in front: with two windows that is a guess, and a page
offered as another window's is shown to whoever watches that one. Until a
window on a launcher's connection has named itself, an app with several
windows has that window's page offered as nobody's. Each frame names its
window too (`instance` on `PaintStream`) and is published only as the page
its connection offered; one that names another window is refused and
published as nobody's. A window whose toolkit predates this names no window
in its frames, which are its connection's page all the same.

**Who is sent it.** A share offers a particular window to eligible workspace
members. A viewer explicitly requests that window in that workspace. The host
checks the member, current window grant and device before publishing. A
subscription alone does not start the stream. Private windows never offer
their pages. Leaving discards the frame, image cache and accessible text on
that viewer. The next watch starts with a fresh whole page.

**How large a page may be.** The page handed over is the whole document, not
the part in view. Measured on the engine, in a window of 1280 by 800: a
form of eight questions is a whole frame of 1.8 KB, a form of 240 questions
45 KB, an article of 180 paragraphs 109 KB with ten photographs of 3.1 MB
together (the largest 1.35 MB), a table of 2000 rows 1.7 MB, a table of 5000
rows more than 4 MB. What the theme paints of a form's controls is about
300 bytes of the eight questions. The sizes are of the machine that
measured: every run of text carries its family list, and that machine's
engine sets a page that names no face in its sans, which is a shorter list
than the engine's standard face by name. One message from the app to its session carries less than 1 MiB, so a
payload goes in parts of at most 700 KiB, in order, and the app sends only
as much as its connection has room for, the rest once the session has read
on; the session joins the parts. The live session carries a payload as one object
of at most 4 MiB less the 52 bytes sealing adds, and that is the bound: a
whole frame larger than it reaches nobody. The app does not keep quiet
about such a page: it sends the size and the start of the frame, the
session reads from the first part that the page is too large, and the
sharing device says so in its own words ("The window's page is too large to
send to the devices showing it") instead of waiting. The watching device
has no message for the reason: it says, as of any page that does not come,
that the device running the window was asked and sent none. The app is
asked again every ten seconds, since a page changes. The images of a page
are handed over as the share has room for them, and none twice.

**What it costs.** While a window is watched its page is captured when the
engine painted it anew, at most every 50 ms. A page nothing changes costs
nothing: the engine wakes nobody, no frame is drawn and nothing is handed
over, measured over four seconds watched and four unwatched. A change the
page makes to itself is in what was handed over about 20 ms later. The
changes are taken where the engine's events are taken, so none waits for a
frame to be drawn; a change that comes sooner after a capture than those
50 ms is captured when they have passed, at a wake the view asks for. A
capture is asked for once, and its answer is the page however long the
engine takes over it: a large page on a busy machine takes longer than
three seconds, and asking again would have the engine start over. An engine
that has not answered after three seconds is asked something small behind
the capture, and again each time after twice as long. What an engine is
asked behind a capture it answers behind it, so one still at work answers
the capture first, and one that lost the request answers the small ask
alone and is then asked for the capture again.

## A form as typed actions

A form is what a page asks of whoever fills it in. The forms read turns each
form into that: its questions by name, each of a kind (text, date, one of,
any of, yes or no, secret, file), the answers it offers, which are required,
what each holds now and the buttons that send it. Questions that share a
label are named with their group ("Date of birth: Day"). Radios of one name
are one question; so are checkboxes of one name.

Answering is one action: the answers by name, and whether to send. It
replaces a find, a fill and a check per control, and it reports per answer.
An answer that opens a new question ("Which country?") is said, and the form
is not sent while a required question is empty.

**A form on a page built of components asks what a person sees.** A form's
questions are the fields drawn in it, found along the tree a read follows: a
field inside a component, a field the page hands a form component, and a
form that itself stands inside a component are asked like any other, each
named by the label its component draws. A component that is a field itself
and draws no input of its own is a yes-or-no question when it says it is a
checkbox or a switch; otherwise it is listed as out of reach, with the
reason, and an answer for it is refused by name, never placed somewhere
else. A button a component draws is pressed, and the answer says whether the
form then sent, whether the page took the sending for itself, or that
nothing was sent. A page without components is read as it always was, so a
form remembered from an earlier visit keeps its signature.

**Fallback is per field, never silent.** What the form action cannot place
is named with the reason and the ref its own action takes: a secret goes
through the secret fill and its consent, a file through the file action, an
editor written by typing through the fill action. Below those are pointer
and key gestures, and below those the picture of the page. The order is
always typed form, then the element's own action, then gestures.

**A form is an action of the page.** Each form a page is known to ask is an
action of `browser.page` named after it ("Apply for a visitor visa"), with
one typed parameter per question: text, a number, a date, a tick, or a
choice held to the answers the form offers, and required where the form
requires. A secret or a file is no parameter; the action says which action
takes it. The palette, a script and an agent list it beside the page's other
actions and run it with arguments, and the action API refuses a wrong type or an
answer the form does not offer before anything reaches the page. Sending a
form is a second action of its own, so answering never sends: an agent
fills, a person reviews, and sending is decided apart.

**The second visit.** What reading a site's forms found is remembered in the
Browser's document, by site and signature. A page of a remembered site
publishes its forms' actions at once, before anyone reads it. The action
names its form by signature and the engine answers only a form that still
has it, so a form that changed is refused with `form_changed` and nothing
is placed. The window then reads the page's forms itself, as the tab's
unnamed actor, and that read replaces the actions and the memory. What is
remembered is a form's shape, never what anyone answered.

## Other devices

A Browser window runs on the device that opened it. Other shells can show
the app and device in the shared layout without opening a browser or learning
the address. Each window's local page record uses `readers: author here`.
Browser windows use the system's [continuity and window sharing
actions](workspace.md), as follows.

- **Open here** asks the source for the exact HTTP(S) address and opens
  it in a separate browser on one of the person's own devices. The offer
  stores no URL. Simple searches and article sections keep their destination.
  The handoff carries no cookies, form values, navigation stack or scroll
  offset. A private, visitor, paused or website-account window makes no offer.
- **Share live with workspace** offers one window. An eligible viewer
  chooses **Watch live** to follow scroll and navigation. The masked
  display list travels through the live session to the read-only viewer.
  Ordinary page content and plain text fields are visible. Masking cannot
  identify sensitive words that a site prints as ordinary text.
- **Leave live view** ends one viewer's participation. They can join again
  while the offer stands. **Watch live** again shows the presenter's
  current page and position. **Stop sharing** ends the offer and clears
  the live view for everyone. Once the original offer has ended, the
  presenter must share again and each viewer must choose the new offer.
  A link interruption alone can show **Reconnecting**. Neither rejoining
  nor opening a new offer merges a separate page, its history or its
  unsent form with the presenter. There is no separate Relink command.
- **Actions** still require the authority to act on the source window.
  A remote agent uses the desktop's MCP server with a verified identity
  and receives only the permissions granted to it.

After a native presenter restarts, a new share can retire an older offer
from that presenter. The session needs the original window placement, the
matching signed Viewer grant and a completed local receipt whose publisher
has released its lock. An active second share stays open. If the evidence
is missing, the session leaves the grant alone. An old tile can remain in
the layout with sharing off. A fresh share always requires the viewer to
choose **Watch live**.

### When the device service restarts

On Linux an open Browser window can outlive the device's daemon. While
its connection is down, an eligible ordinary page shows the last local
picture with a read-only notice. There is no live page for a viewer to
follow during that interval. The window keeps its own engine, including
its scroll position and unsent text.

The session holds an anonymous memory file for that window. The device
service signs a small reading of the current ordinary HTTP or HTTPS
page, including its identity, address, title, placement, zoom and mute
setting. The file holds no form answers, cookies, page history or
picture. It stays on this device and goes away with the window. Private,
visitor, website-account and paused-history pages are ineligible.

After a restart the service checks the original launcher, package,
workspace, person and current permissions. The new host and the original
window must agree on the exact page and committed address. The window
acknowledges the handover once. A pending permission, a changed document
or a failed check prevents takeover. Recovery never submits the address
field or repeats a click. A later request for a saved login needs a fresh
connection from the original launcher. A closed app or a reboot ends this
recovery path.

### Private windows and downloads

A new tab from a private window, whether opened by the page, from the menu
or by pressing Ctrl+T, gets a disposable profile. Closing that window clears
its download entries and excludes the page from the shell's reopen list.

For a page download the system asks for approval on the originating device.
Chromium finishes the original response using that page's profile. Only the
window receiving it shows progress and can cancel it. Closing the page while
it is receiving the file or awaiting a destination withdraws the request.
The system picker receives the completed file. Browser records a save only
after the picker confirms the write.

An ordinary window's finished download entry belongs to its author, like
browsing history. A private window shows its own entries until it closes.
In either case the file stays where the person saved it. A workspace folder
can make the file available to people who have access to that folder.

The session tests exercise the receiving compositor and its accessible
text, including a lost update and a fresh whole page. The multi-machine
scenarios in `scripts/e2e-remote/run.py` check each direction of sharing,
including explicit watching, a changed form, password masking and clearing
the viewer's copy when the share ends.

## The cases

| Case | How it holds |
| --- | --- |
| Two agents, one tab | Turns, own reads, told of the other, one record |
| Two agents, two tabs | Two pages with two records; one profile, so the site's own session (a basket, a sign-in) is shared between them |
| Two devices, one tab | A viewer follows a shared page read-only. Opening the address locally starts a separate page. |
| Two agents and a person | The person's typing is direct input; the review read tells the three apart |
| Three devices, one tab | Each viewer chooses when to join or leave. The presenter controls navigation and scrolling. |

## Limits

How many can work in one tab is bounded in six places. Each says what
happens to the one beyond it.

- **Connections to the desktop's MCP server: sixteen at once.** One count
  holds the login's own programs, the programs inside its environments and
  the agents on the person's other devices together, so sixteen agents, on
  however many machines, is the most one desktop serves at a time. A
  connection holds its place from the moment the MCP server takes it, while the
  person is still asked about it, until it closes. The next connection is
  told that the MCP server is serving sixteen connections, as many as it serves at
  once, that it is closed and nothing it asked ran, and to connect again
  once one of them has closed. It is not queued; one that connects after
  another has closed is served. A runtime that runs without the desktop
  serves sixty-four connections on its own endpoint and tells the next the
  same.

  A program at the MCP server's own socket, or at an environment's, reads the
  refusal as an error that names no request, since none of its requests was
  read. An agent on another device reads it as the server's answer, in place
  of the answer that the server opened: the device that carries it tells its
  client that the other device did not let it in, and why. Connections from
  other devices arrive between the passes of the session that serve them.
  Each takes its place as it arrives and waits in it, so no more of them
  wait than the MCP server has places free.

  Who may connect is decided before the MCP server says it is full. A program of
  another account or inside a sandbox, a program outside the environment
  whose socket it reached, and a device that is not the person's are refused
  as that, whether the server has room or not. The refusal names the bound,
  which is the same for everyone, and nothing of who holds the places.

  Places are also held by what is no agent of this desktop: a client this
  desktop carries to another device's server, for as long as it is carried,
  which holds a place at that server too, and a program inside an app that
  drives the control protocol. Asking whether a device's server answers takes
  none.

  The number is what a connection costs the session. Each keeps two threads
  of the compositor's process for as long as it lasts. The requests of all
  of them, sixteen working for each, are worked on one runtime thread and
  eight blocking threads the connections share, and what they ask of the
  session itself is answered on its loop's pass, between frames. A tab runs
  one page action and holds eight waiting, so sixteen agents already
  outnumber the turns of a tab they share. A runtime without a desktop
  serves more because its process draws nothing. No place is kept for a
  device or a program: sixteen connections from one of them, admitted or
  still waiting for the person's answer, leave none for the others.
- **Requests of one connection: sixteen work at once, sixty-four work or
  wait.** A seventeenth waits for a turn and takes the first one freed, by
  an answer or by its caller's cancel. One past sixty-four is refused at
  once: it is told that it was not run and changed nothing, and to send it
  again once one of the others has answered. Asking how a request stands,
  and cancelling one, take no turn.
- **Page actions in one tab: one runs and eight wait.** One more is turned
  away at once, told what holds the tab and to ask again once the others
  have answered. One that has waited thirty seconds is answered as never
  run. Eight reads of the tab's record are with the engine at once, beside
  these.
- **Actors a window remembers: sixty-four**, beside every actor whose page
  action runs or waits (see "What the tab guarantees").
- **Devices in a workspace's live session: each hears thirty-two others.** A
  shared window, presence and a call travel the workspace's live session, and
  a live session reads the devices in it one by one: three tracks of each, which
  the reading device and the relay hold open for as long as the device is
  there. Thirty-three devices of one workspace therefore all hear each
  other (`MAX_HEARD` in `crates/core/tilo-live/src/live_session.rs`). A device
  beyond that is in the live session and is heard by whoever has room for it. A
  device that has no room for it does not hear it and says so: its live session's
  row counts the devices it does not hear (`unheard`), says why by a word
  (`unheard_why`: `reading-bound`) and in the person's words (`not_heard`),
  and reads them once one it hears has gone. The number is what a further
  device costs, not what the transport allows. Measured with every device
  and the relay in one process, each device a device hears holds about 250
  KiB: 277 MiB for thirty-three devices that all hear each other, a
  gibibyte for sixty-four and 4.3 GiB for a hundred and twenty-eight, and
  the relay is a member's own device. The carrier allows an admitted
  connection the streams thirty-two devices take, 344 bidirectional and
  640 unidirectional (`MAX_BI_STREAMS`, `MAX_UNI_STREAMS` in
  `crates/core/tilo-live/src/native.rs`): twice the tracks read, since a
  track is asked about on a second stream while it is opened, and nothing
  ends an ask that waits for a stream. It allows them on the connection
  itself, once its session is admitted, so a session's endpoint, which is
  bound with the transport of its other protocols, and an endpoint bound
  for the live session alone allow the same. Before that a connection is allowed
  four of each (`PREFACE_BI_STREAMS`, `PREFACE_UNI_STREAMS`) on an endpoint
  bound for the live session, and what its transport allows on a session's. The
  relay admits no fixed number of sessions: who is in the live session is the
  workspace's membership, which has no count of its own (one person's
  devices are 256 at most, `MAX_DEVICES` in
  `crates/core/tilo-peer-state/src/state/personal.rs`).
- **Sessions a live session's relay is admitting: sixteen at once, four of them at
  most of one endpoint, and four more of strangers** (`MAX_ADMITTING`,
  `MAX_ADMITTING_OF_ONE`, `MAX_ADMITTING_STRANGERS` in
  `crates/core/tilo-live/src/relay.rs`). That is what a relay holds for
  devices it has not judged yet, each for no longer than its preface and
  its setup may take. One more is closed at once as busy, with nothing of
  it read and nobody judged: that is no refusal. An endpoint that none of
  the workspaces the relaying session read names as a device waits in the
  four places for strangers, so whoever reaches the relay and says nothing
  holds those and none of the sixteen, and no endpoint holds more than
  four places whatever it opens. Who is admitted is what it was: every
  session is judged by its grant, wherever it waited. The device that was
  told busy asks again after a second, then two, four and eight, and every
  fifteen from then on, each wait up to a quarter shorter by the device's
  own key (`retry_wait` in `crates/desktop/session/src/live.rs`), so that
  the devices a relay turned back in one moment do not come back in one
  moment, and is taken in once the relay has room. Until then its live session
  reads as told busy by the relay, by name (`relay-busy`), never as
  refused, the relay lists nobody as turned away, and a live session that was
  open before keeps its session while it dials.

What checks this: the runtime's tests reach its endpoint's sixty-four
connections and a connection's sixteen and sixty-four requests through the
endpoint's own accept loop on a socket, and make room as a client does, by
an answer, a cancel and a closed connection. The session's tests reach the
MCP server's sixteen in one session through its own socket, an
environment's socket and the device's endpoint: seven programs of the login,
three inside an environment and six agents on two other devices are served
at once, the next is refused by each way in, in the same words and without
the person being asked, a device of somebody else's and a program outside
the environment are still refused as that, and a connection that closes
makes room for one that came another way. A second test holds the
session's loop still: sixteen connections from other devices are told the
server opened, the next is refused, and the sixteen are served on the pass
that follows. The Browser and window tests check independent
change cursors, matching record entries, field attribution and private
window refusals. The live session's tests
stand thirty-three devices in one workspace's live session through a relay their
endpoints reach with four streams until they are admitted, and read that
every one hears every other; with thirty-six, that each hears thirty-two,
counts three as not heard, and hears everyone again once three have gone.
They hold sixteen sessions of a workspace's devices in a relay's admission
and read what the next is told, before and after one of the sixteen is
through, and that devices the workspace does not hold wait in places of
their own and are refused once judged; they open sixteen silent sessions
from endpoints nobody knows and read that sixteen devices of the workspace
are all taken in at once meanwhile; they open sixteen sessions from one
device and read that it holds four places; and they cut the carrier of a
live session whose relay is at its bound and read that it dials until it is
carried again. Two real sessions run the stranger case: one is started
against the relay of the session hosting its workspace while sixteen
endpoints nobody knows hold that relay, and is in the live session at once, never
told busy. The session's own tests read the access, the state and the
words, English and German, of a live session whose relay was busy and of one that
does not hear every device, the latter from a live session with three devices
more than it reads.

## Not built yet

- **A page's forms as actions: what is left.** The window reads its page's
  forms itself, as the tab's unnamed actor: once the page has loaded, when
  it moves to another address, when a form action's answer says the form
  became another form, offers other answers or is no longer on the page, and
  when the engine says a form of the page appeared, changed or went. So a
  first visit, a form that grew and a form the page's own script draws later
  have their actions without an agent's read. With an engine that does not
  tell page events, a form drawn later becomes an action only at the
  window's next read or when an actor reads the page's forms. On a page that
  holds a sign-in the window's read publishes each question without the
  answers it offers, until an actor the person admitted reads the page. A
  form in a frame is answered as one typed action through `fill-page-form`
  with its frame, but is no action of the page named after it: the page's
  forms read lists neither the frames a page holds nor their forms, so the
  window cannot find a frame's form without reading the page's outline, and
  nothing is remembered of a frame's forms. Of several forms that ask
  exactly the same the action answers the first.
- **Site memory: what is left.** What the Browser remembers of a site's
  forms is listed by typed actions and shown in the site panel, where one
  form or the site's forms are forgotten; clearing a site's data forgets its
  forms, and clearing all site data forgets every form. No screen lists
  every site, a forgotten site is remembered again on its next visit, and
  clearing data on exit does not forget forms. Memory is the workspace's
  document, so visiting a page that asks a form writes that site and path
  there, except in a private window or while history is paused. It knows
  nothing a form does not show: which answer a site wants where is still the
  agent's to learn.
- **Devices in the record: what is left.** The device is known for an agent
  whose connection works in a run of its own, which is every connection the
  server admits in a workspace that confines its agents to runs. A connection
  that works in no run is recorded under the server's own name for it and has
  no device beside it. A private window keeps no record, so its review
  names no device. The name kept is the one the device had when it acted: a
  device renamed later is still found by its key. Direct input through a
  shared window names no device (see "Who types").
- **Holds in the record: what is left.** When the person denies the action
  whose run reached a hold, the action system ends that invocation and the
  window is not told: the hold is set down as dropped once the window's own
  deadline passes, not as kept when they said no. A held download the person
  cancels in the downloads list, instead of answering it, has no entry for
  how it ended, and a download is not ended by its page going away: the offer
is the engine's. A tab that closes with something held sets nothing more
down.
  The record does not tell a departure the page sent on its own from one the
  person at the window started: both are under nobody's name.
- **Presence on the page.** Where each actor is acting, drawn on the page
  for everyone watching, as agents are shown in other apps.
- **Who types.** Direct input is one source. Input that arrives through a
  shared window should carry the person it came from.
- **Acting in a page from another device.** A device that shows a Browser
  window draws its page and sends it nothing: a click or a key in that tile
  reaches no one. Whoever is on another device acts on the page through the
  tab's actions.
- **Another member's agent.** An agent reaches a desktop through its agent
  agent API, which admits the devices of the desktop's own person. A device of
  another member of the workspace sees a shared tab, but its agent has no
  route to the tab's actions.
- **Several machines in one tab: what is left.** Three machines answer one
  form in one tab on the machines the remote end-to-end run boots, and the
  record names their devices. Two things are not shown there. A window
  shared with the workspace has not been seen drawn on the person's other
  device on those machines: when the step last ran, the share's start
  crossed and the watching tab kept the card of a window still arriving,
  while both sessions read as if it were pictured. The session handed that
  tab's tile the page's objects in the live session's framing, which the tile cannot
  read; that is closed, and two sessions on one relay now carry a page from
  the window to the watching tab in a test. The step reads the page's text
  off the watching shell rather than take the sessions' word for it. When it
  ran with that, the page still did not come: the watching shell asked for
  it, the sharing session read that it was asked for, and the Browser was
  never asked. The session wrote its ask for a whole frame to the connection
  that names the window's tab, and the connection of an app's first window,
  which its launcher makes before the app starts, names none; the tests
  handed the session a page with no app on a connection. The ask now goes to
  the connection the app offered its page on, and a test has an app on such
  a connection be asked there and answer there. That a real page then hands
  its whole frame over is held on the engine's side: a suite runs the page
  as the Browser runs it, plays the session's ask and reads the frame out of
  the share's outbox (`crates/engines/chromium-host/chromium/tests/page_share.py`). An app
  that is asked and hands nothing over within ten seconds is asked again,
  and both devices say which side waits: the sharing one that the window's
  app has not handed its page over, the watching one that the device running
  the window was asked for it and sent none. The step has not been run on
  machines since. What a page on its way was found to do wrong since, and
  what is left of it: a page was offered as the page of the app's window in
  front, whichever window spoke; every window of a process shared one
  outbox and one watched flag, so a window's frames could leave on another
  window's connection and be published as that window's, and stopping one
  window's share stopped them all; a page was published to any member's
  shell that asked for it, shared or not; a whole frame or an image over
  700 KiB was dropped in the app without a word, so a table of 2000 rows
  never arrived and an article arrived without its largest photograph; and
  a view drawn from pixels said after its first capture, for as long as its
  window lived, that it had something to repaint. All of these are closed,
  each held by a test (the session's two-window, parts, too-large and
  unshared tests; the toolkit's; the engine suite on pages of real size).
  Left: a picture of more than 4 MiB is not handed over, and its page
  arrives without it, which the device showing the page cannot tell from a
  picture still loading. A page that grows too large while it is watched
  stays on the watching device as it last arrived, and that device is not
  told. A page so large that the engine takes longer than three seconds
  over its capture (a table of 12000 rows) was never handed over, each
  capture given up and asked for again; its capture is now waited for, and
  until it comes the page is said as one its app has not handed over. A
  Browser built before this, with two
  windows in one process, still mixes their frames on its side; the session
  cannot tell them apart, since such frames name no window. Each session says how far its live session
  came, what a share waits for, whether a shared window went out and whether
  the watching tile holds it, and, for the device relaying a live session, which
  devices it turned away and why, which is what the step reads when a page
  does not arrive or does not go on arriving.
  And nothing has run more than three machines. What bounds their number is
  under "Limits". The MCP server's sixteen connections are reached with one
  session and the endpoints of two more devices on one machine, not by
  machines, and nothing keeps a place at the server for each device.
  Thirty-three devices that all hear each other, a
  live session past its bound and a relay at its admission bound have run in
  tests on one machine, never on real ones, and no real session has been
  told busy by a real relay in a test: since endpoints nobody knows no
  longer hold a relay's places, only sixteen of a workspace's own devices
  asking at once fill them, which is sixteen sessions with a shell each.
  The live session's bound of thirty-two devices heard is what a device costs
  today, not what a workspace may hold. Each device read is three
  subscriptions on the reading device and on the relay, so a live session grows
  with the square of its devices; what takes that away is the relay
  carrying every device's presence on one track of its own, and a call's
  audio asked for only while a call runs, and neither is built. Past the
  bound, who a device hears is whoever it came to first, not whom its
  person works with. A relay's memory is bounded by no number of
  sessions: each admitted device reads up to thirty-two. A device of this
  build under a relay of an earlier one is allowed about a hundred streams
  where it asks for up to two hundred, and from about thirty devices on
  the further ones are then neither read nor counted. The relay's reading
  does not say how often it was at its bound, and each admission and each
  change of a workspace's membership reads that membership once for every
  device in the live session. An engine event without a matching
  action sequence can still say `device_unknown`.
- **Gestures in a frame: what is left.** Hover, drag and a drawn path on an
  element of a frame run in the frame's document, a point over a frame is
  answered with the frame's own element, and a find and a search look in the
  frames a page shows: on their own when the page has no match, beside the
  page when asked, saying the frame of what they found. Both ends of a drag
  are elements of one frame; a drag from a frame to the page, or to a point,
  is refused. The Browser's tests check that these requests reach the engine
  and its answers reach the caller; the gestures themselves and choosing
  files in a frame are checked in the engine's tests, not through the
  Browser.
- **Paragraphs in the reader view of old layouts.** An essay set in a table
  or run on in one block is read as an article. Its paragraphs, parted by
  line breaks, are shown with those breaks rather than as paragraphs.

## Checked against the principles

- **One resource/action/view model.** Every actor uses the page's published
  actions. The record offers no action that writes it: actors read it
  through the page's action, and the Browser alone sets actions down. The
  form action is one more action on the same resource, not a second way in.
- **State is CRDT-backed changes.** The page's state is the site's, in the
  engine. What Tilo adds about it is resources: the record, each action a
  recorded change by its actor that only the window writes, and the shape
  of the forms a site asks, in
  the Browser's document. The window holds only where its engine's own count
  stands against the record.
- **The system does what is needed more than once.** Turn-taking, per-actor
  reads and the record are the tab's, so no agent implements locking or
  bookkeeping of its own.
- **The nice properties come by default.** An agent written for one actor
  works unchanged beside others: it is queued, told what moved and recorded
  without asking for any of it.
