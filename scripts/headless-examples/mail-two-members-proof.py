#!/usr/bin/env python3
"""Two members of one workspace read the same mailbox in the tilolang Mail, and either answers from it.

Ada's session hosts the workspace and Bo's joins it ([`two_people.joined`]). Ada opens the tree's
tilolang Mail, installed as a signed package, on the strip they share, and lets it reach the
network; the window comes to Bo's shell as well, his own device running it with the grant Ada
gave, so he is asked nothing. A message comes into the workspace's mailbox the way `tilo migrate`
brings one in, through Mail's own `deliver_message` action on Ada's session, and opens no window
of its own. Both windows list it: the workspace keeps one mailbox, not one per person. Each of them then opens it
and presses Reply, and their composer answers the message's sender under "Re:" its subject.

    python3 scripts/headless-examples/mail-two-members-proof.py --out DIR [--build]

Neither shell may show an error notice at any point: one fails the proof. Both shells are
written to DIR at each step (ada-STEP.png, bo-STEP.png) with the controls each
shows (ada-STEP.json, bo-STEP.json); a step that fails leaves both shells as they stood
(host-failed.png, peer-failed.png). The verdict is DIR/summary.json.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from real_apps import BUILD, REPO, Failed, Session, address, build, run, until  # noqa: E402
from real_apps import checked_output, invocation, live_listing, window_workspace  # noqa: E402
from two_people import joined  # noqa: E402

_spec = importlib.util.spec_from_file_location("app_walk", Path(__file__).with_name("app-walk.py"))
walk = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(walk)

MAIL = "so.tilo.mail"
SUBJECT = "Quarterly invoices"
SENDER_ADDRESS = "grace@navy.example"
SENDER = f"Grace Hopper <{SENDER_ADDRESS}>"
BODY = "Please confirm the totals by Friday."
RECEIVED = "2026-11-12T09:30:00Z"
SENDER_NAME = "Grace Hopper"
MESSAGE_ID = "<invoices@navy.example>"


def mail_tapp(out: Path):
    """What both sessions install: the tilolang Mail built against the runtime the host holds."""

    def built(state: Path) -> list[Path]:
        runtime = (state / "apps/runtimes/.version").read_text().strip()
        tilolang = next(p for p in (state / "bin/tilolang", BUILD / "bin/tilolang") if p.exists())
        run([tilolang, "build", "--locked", REPO / "apps/tl/mail", "--search", REPO / "apps/tl",
             "--out", out, "--tilo-runtime", f"tilo-runtime/{runtime}"])
        return [out / "mail.tapp"]

    return built


def targets_of(session: Session) -> list[dict]:
    """The controls `session`'s shell shows, by name, what it does and rectangle."""
    return session.targets()


def names_of(session: Session) -> list[str]:
    return [target["name"] for target in targets_of(session)]


def shown(session: Session, out: Path, step: str) -> None:
    """Write what `session` shows now as `step`: its shell, and the controls on it."""
    who = "ada" if session.tag == "host" else "bo"
    session.snapshot(out / f"{who}-{step}.png")
    (out / f"{who}-{step}.json").write_text(json.dumps(
        [{"name": t["name"], "identity": t.get("identity")} for t in targets_of(session)], indent=1))


def mail_windows(session: Session) -> list[dict]:
    """The Mail windows `session`'s shell shows, named by the page each stands on."""
    return [w for w in session.windows() if w.get("app_id") == MAIL]


def title_of(session: Session) -> str:
    """The title of the one Mail window `session`'s shell shows."""
    windows = mail_windows(session)
    if len(windows) != 1:
        raise Failed(f"{session.tag}'s shell shows {len(windows)} Mail windows: {windows}")
    return windows[0].get("title") or ""


def own_mail_window(session: Session) -> dict | None:
    """The Mail window `session`'s own device runs and has mapped: not the tab of one that is
    only held for it, or still waits on a question."""
    return next((w for w in mail_windows(session)
                 if w.get("window") is not None and w.get("rect")), None)


def comes_to(session: Session, deadline: float = 180.0) -> dict:
    """The Mail window another member opened on the shared strip, run by `session`'s own device.
    The network grant it needs is the workspace's, so the device asks its person nothing: a
    question it put up before the grant arrived is taken down once it does."""
    try:
        return until(f"{session.tag}'s own Mail window on the shared strip",
                     lambda: own_mail_window(session), deadline, 0.25)
    except Failed as failed:
        state = session.state_dump()
        raise Failed(f"{failed}; its Mail windows: {mail_windows(session)}; its overlays: "
                     f"{state.get('chrome', {}).get('overlays')}; its notices: "
                     f"{state.get('notifications')}; its questions: "
                     f"{session.control({'op': 'questions'}).get('answer')}") from failed


def one_window_each(sessions: dict[str, Session]) -> dict[str, int]:
    """Each shell shows the one Mail window on the shared strip, and nothing a delivery opened."""
    counts = {who: len(mail_windows(session)) for who, session in sessions.items()}
    if any(count != 1 for count in counts.values()):
        raise Failed(f"one delivery left these Mail windows: {counts}; "
                     + "; ".join(f"{who}: {mail_windows(session)}"
                                 for who, session in sessions.items()))
    return counts


def open_mail(session: Session, deadline: float = 180.0) -> dict:
    """Open the tilolang Mail through the desktop's own launcher. The app asks for the network it
    reaches its accounts' servers over, which the shell puts to the workspace's people: the window
    opens once one of them allows it."""
    session.open(MAIL)

    def opened():
        window = next((w for w in session.windows() if w.get("app_id") == MAIL), None)
        if window is not None:
            return window
        if any(target["name"] == "Allow" for target in targets_of(session)):
            print(f"==> {session.tag} allows {MAIL} the network it names", file=sys.stderr)
            session.click_named("Allow")
        return None

    return until(f"the window of {MAIL}", opened, deadline, 0.25)


def click_row(session: Session, wanted, what: str, deadline: float = 180.0) -> None:
    """Press the first control on `session`'s shell whose name `wanted` accepts."""
    target = until(f"{what} on {session.tag}'s shell",
                   lambda: next((t for t in targets_of(session) if wanted(t["name"])), None),
                   deadline, 0.5)
    session.click_named(target["name"])


def deliver_action(session: Session) -> dict:
    """Mail's `deliver_message` action, as the session lists it for agents and scripts."""
    seen: dict = {"apps": set(), "mail": []}

    def found():
        rows = session.actions("")
        seen["apps"] = {row.get("app_id") for row in rows}
        seen["mail"] = sorted({"#".join(address(row) or ("", "")) for row in rows
                               if row.get("app_id") == MAIL})
        offered = [row for row in rows if row.get("app_id") == MAIL
                   and (address(row) or ("",))[-1] == "deliver_message"]
        if len(offered) > 1:
            print(f"deliver_message is listed {len(offered)} times: "
                  f"{[(row.get('provider'), address(row)) for row in offered]}", flush=True)
        return offered[0] if offered else None
    try:
        return until("Mail's deliver_message action to be listed", found, 180)
    except Failed as failed:
        # What was listed instead: Mail's other actions, or no Mail at all, tell a window that
        # published without the action from one whose surface never reached the listing.
        raise Failed(f"{failed}; Mail's rows listed: {seen['mail'][:40]}; apps listed: "
                     f"{sorted(app for app in seen['apps'] if app)}") from None


def deliver(session: Session) -> dict:
    """A message for the workspace's mailbox, brought in as an import brings each one."""
    action = deliver_action(session)
    print(f"delivering through {action.get('provider')} at {address(action)}", flush=True)
    answer = session.invoke_row(action, {
        "from": SENDER,
        "to": "Office <office@company.example>",
        "subject": SUBJECT,
        "body": BODY,
        "date": RECEIVED,
        "folder": "inbox",
        "message_id": MESSAGE_ID,
    })
    if isinstance(answer, dict) and "Failed" in answer:
        raise Failed(f"the delivery was not taken: {json.dumps(answer)[:1500]}")
    return answer


def list_it(session: Session, out: Path, delivered: dict) -> dict:
    """`session`'s window lists the message, and says the page it stands on. A message delivered
    from outside the accounts is kept with the recovered mail, which the person opens from the
    sidebar as they would: a workspace with no account opens Mail on its drafts. A window that
    never lists it says what it showed instead, and where the message was delivered."""
    click_row(session, lambda name: name == "Recovered mail", "Mail's recovered mail")
    try:
        until(f"{session.tag}'s Mail to list the message from {SENDER_NAME}",
              lambda: any(SENDER_NAME in name for name in names_of(session)), 180, 0.5)
    except Failed as failed:
        shown(session, out, "unlisted")
        raise Failed(f"{failed}; its window titled {title_of(session)!r} showed "
                     f"{[name for name in names_of(session) if '~' not in name][:60]}; the delivery: "
                     f"{json.dumps(delivered, default=str)[:1500]}") from None
    shown(session, out, "listed")
    return {"title": title_of(session), "rows": [name for name in names_of(session)
                                                 if SENDER_NAME in name]}


def open_it(session: Session, out: Path) -> dict:
    """`session`'s person opens the message: the window stands on the conversation's page."""
    before = title_of(session)
    click_row(session, lambda name: SENDER_NAME in name, f"the message from {SENDER_NAME}")
    names = until(f"the conversation open on {session.tag}'s Mail",
                  lambda: (now if title_of(session) == SUBJECT else None)
                  if (now := names_of(session)) else None,
                  60, 0.25)
    shown(session, out, "reading")
    return {"title": title_of(session), "was": before,
            "controls": [name for name in names if name in ("Reply", "Reply all", "Forward")]}


def conversation(delivered):
    """The import creates one recovered thread and its message, both in this Mail root."""
    value = delivered["Completed"]["output"]["value"]
    message = value["id"]
    root, _, child = message.partition("/")
    made = value["made"]
    if (value["app"] != MAIL or value["kind"] != "tl.so.tilo.mail.Message"
            or not root.startswith("root-") or not child or len(made) != 2
            or any(row["address"] != f"tl:{MAIL}:{row['id']}"
                   or not row["id"].startswith(root + "/") for row in made)
            or sum(row["id"] == message for row in made) != 1):
        raise Failed("delivery did not identify one Mail conversation and message")
    return f"tl:{MAIL}:{root}", next(row["address"] for row in made if row["id"] != message)


def mail_read(session, workspace, item, provider=None):
    """Use only the joined workspace's live Mail read. Never invoke Reply to diagnose a click."""
    peer, rows = live_listing(session, MAIL, workspace)
    reads = [r for r in rows if r.get("app_id") == MAIL and address(r) == (item, "read")]
    if (not peer or provider not in (None, peer) or len(reads) != 1
            or reads[0]["provider"] != peer or reads[0]["resource"]["id"] != item):
        raise Failed("Mail's live reader changed or is ambiguous")
    request = invocation(peer, item, "read", {}, 10000)
    value = checked_output(session, request, "Mail read")["value"]
    if not isinstance(value, dict) or value.get("item") != item:
        raise Failed("Mail returned another item")
    return peer, value


def mailbox(session, workspace, root, provider=None):
    peer, mail = mail_read(session, workspace, root, provider)
    fields = mail["fields"]
    drafts, accounts = fields["drafts"], fields["accounts"]
    for page in (drafts, accounts):
        if page.get("next") or page.get("truncated") or page["count"] != len(page["items"]):
            raise Failed("incomplete fixture mailbox")
    ids = {row["item"] for row in drafts["items"]}
    if len(ids) != drafts["count"] or any(not item.startswith(root + "/") for item in ids):
        raise Failed("ambiguous draft list")
    return peer, ids, bool(accounts["items"])


def check_writes(session):
    # This fixture starts fresh. A transient notice can disappear before the next capture.
    if any("a change was refused" in line and MAIL in line and
           "may not write the unit (document)" in line for line in session.log().splitlines()):
        raise Failed(f"{session.tag}: Mail document write refused")


def reply_window(session, workspace):
    windows = mail_windows(session)
    if (len(windows) != 1 or not windows[0].get("active")
            or window_workspace(session, windows[0]) != workspace):
        raise Failed("expected one focused Mail window in the joined workspace")
    window = windows[0]
    names = names_of(session)
    if any(name.startswith("Save failed") for name in names):
        raise Failed("Mail showed a save failure")
    if "Mail wants to use the internet" in names:
        raise Failed("a permission sheet covers Mail")
    targets, guard = walk.client_targets(session, dict(window, workspace_id=workspace))
    return window, targets, guard


def check_draft(draft, with_account):
    fields = draft["fields"]
    quote = f"\n\nOn {RECEIVED}, {SENDER_NAME} wrote:\n> {BODY}\n"
    if (not ((draft.get("created") or {}).get("who") or {}).get("actor")
            or draft.get("kind") != "tl.so.tilo.mail.Draft"
            or fields.get("to") != SENDER_ADDRESS or fields.get("subject") != f"Re: {SUBJECT}"
            or fields.get("in_reply_to") != MESSAGE_ID or fields.get("conversation") != MESSAGE_ID
            or fields.get("sent") is not False or fields.get("cc") != "" or fields.get("bcc") != ""
            or not isinstance(fields.get("from"), str) or bool(fields["from"]) != with_account
            or not isinstance(fields.get("body"), str) or not fields["body"].endswith(quote)
            or (not with_account and fields["body"] != quote)):
        raise Failed("the draft does not answer the original message")


def reply(session: Session, out: Path, workspace: str, delivered: dict, replies: list) -> dict:
    """One physical press. Only observations may repeat, including on timeout."""
    check_writes(session)
    root, thread = conversation(delivered)
    window, targets, guard = reply_window(session, workspace)
    peer, before, account = mailbox(session, workspace, root)
    buttons = [t for t in targets if t["name"] == "Reply" and t["shown"]
               and t.get("identity") == thread + "\x1freply"]
    if len(buttons) != 1 or window["title"] != SUBJECT:
        raise Failed("expected the delivered conversation's Reply")
    x, y, width, height = buttons[0]["shown"]
    point = x + width / 2, y + height / 2
    guard["target"] = walk.clear_client_point(window, targets, point, buttons[0])
    if walk.click_client(session, guard, point) != {"ok": {}}:
        raise Failed("Reply was not acknowledged")

    observed = None
    previous = None
    wanted = f"Re: {SUBJECT}"

    def editor():
        nonlocal observed, previous
        current, offered, now = reply_window(session, workspace)
        if any(now["client"][key] != guard["client"][key] for key in ("window", "tab")):
            raise Failed("the Mail window changed after Reply")
        if current["title"] != wanted:
            previous = None
            return None
        visible = [t for t in offered if walk.intersection(
            now["client"]["geometry"], t["rect"], t["shown"])]
        names = {t["name"] for t in visible}
        setup = names & {"Add an account", "Add an account to send"}
        if not {"Subject", "To", "Discard", "Attach"} <= names:
            previous = None
            return None
        if account:
            if setup or not any(t["name"] == "Send" and "activate" in t["actions"] for t in visible):
                raise Failed("the account's composer does not offer Send")
        elif "Send" in names or "Add an account to send" not in setup:
            raise Failed("expected the recovered mailbox's no-account composer")
        _, after, enabled = mailbox(session, workspace, root, peer)
        if enabled != account or not before <= after or len(after - before) != 1:
            raise Failed("Reply did not add exactly one draft to this mailbox")
        item, = after - before
        if observed not in (None, item):
            raise Failed("the reply draft changed")
        observed = item
        if current.get("resource") != item:
            raise Failed("the editor is not on the new draft")
        _, draft = mail_read(session, workspace, item, peer)
        check_draft(draft, account)
        final, _, end = reply_window(session, workspace)
        if end != now or final.get("resource") != item or final["title"] != wanted:
            raise Failed("the editor changed during readback")
        stable = previous == (now, draft)
        previous = now, draft
        return sorted(names & {"Send", "Cc", "Subject", "To", "Add an account to send"}) if stable else None

    try:
        controls = until(f"{session.tag}'s reply composer to open on its new draft", editor, 60, 0.25)
    finally:
        check_writes(session)
    # An unsent draft is author-only. Keep these identities out of the report.
    author = previous[1]["created"]["who"]["actor"]
    if any(item == observed or who == author for item, who in replies):
        raise Failed("the two members did not open distinct drafts as separate authors")
    replies.append((observed, author))
    shown(session, out, "replying")
    return {"title": wanted, "composer": controls}


def no_error_notices(sessions: dict[str, Session]) -> None:
    """Fail on any error notice either shell shows: an error the person reads is a failure of
    the flow, whichever step it came up in."""
    told = [
        f"{who}: " + " — ".join(part for part in (notice.get("title"), notice.get("body")) if part)
        for who, session in sessions.items()
        for notice in session.state_dump().get("notifications", [])
        if notice.get("severity") == "error"
    ]
    if told:
        raise Failed("an error notice came up: " + "; ".join(told))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--build", action="store_true", help="build the nested session first")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if args.build:
        build(apps="")
    summary: dict = {"proof": "mail-two-members", "passed": False}
    try:
        with joined(out, apps="", new_workspace=True, tapps=mail_tapp(out / "tapps"),
                names=("Ada", "Bo")) as (
                ada, bo, workspace, _link):
            summary["workspace"] = workspace
            # Ada opens Mail on the strip they share and lets it reach the servers it names;
            # the grant is the workspace's, so Bo's device runs the window without a sheet.
            open_mail(ada)
            comes_to(bo)
            no_error_notices({"Ada": ada, "Bo": bo})
            for session in (ada, bo):
                shown(session, out, "opened")
            summary["delivered"] = deliver(ada)
            summary["windows"] = one_window_each({"Ada": ada, "Bo": bo})
            # One mailbox for the workspace: the message reaches Bo's window too.
            summary["ada"] = list_it(ada, out, summary["delivered"])
            summary["bo"] = list_it(bo, out, summary["delivered"])
            summary["same_mailbox"] = (summary["ada"]["title"] == summary["bo"]["title"]
                                       and summary["ada"]["rows"] == summary["bo"]["rows"])
            if not summary["same_mailbox"]:
                raise Failed(f"the two shells read different mailboxes: {summary['ada']} and "
                             f"{summary['bo']}")
            summary["ada_opened"] = open_it(ada, out)
            summary["bo_opened"] = open_it(bo, out)
            replies = []
            for session in (ada, bo):
                check_writes(session)
            summary["ada_reply"] = reply(ada, out, workspace, summary["delivered"], replies)
            summary["bo_reply"] = reply(bo, out, workspace, summary["delivered"], replies)
            no_error_notices({"Ada": ada, "Bo": bo})
            for session in (ada, bo):
                check_writes(session)
            summary["passed"] = True
    finally:
        (out / "summary.json").write_text(json.dumps(summary, indent=1, default=str))
    print(json.dumps(summary, indent=1, default=str))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Failed as error:
        print(f"FAILED: {error}", file=sys.stderr)
        sys.exit(1)
