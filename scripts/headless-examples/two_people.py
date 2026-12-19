"""Two sessions of different people in one workspace, as the collaboration harnesses start them.

One person's session starts first, holding the workspace its own shell made; that person invites
someone else into it with the shell's own invitation; the other person's session is started with
that link and comes into the workspace on its way up, with nobody at its shell. Each session keeps
its own state directory, its own identity and its own runtime directory, and the shell of each one
stands in the workspace they share, which is where a person works and where their session says
they are.

The two sessions are the ones `real_apps.Session` starts, so the tree's own apps are installed and
launched by the session's own launcher. What a harness does with them is its own: an edit that
crosses, a person arriving and leaving.

    from two_people import joined
    with joined(out, apps="notes") as (host, peer, workspace, link):
        ...
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import os
from pathlib import Path
from typing import Callable, Iterator

from real_apps import BUILD, Failed, Session, address, build, prepare, session_account, until

# The session's own provider, and the resource it publishes the workspace's commands as. The
# invitations into a workspace are the device's, published on the resource below: the desktop says
# which provider lists them, which a session a device's daemon runs may answer as its own.
SHELL = "so.tilo.session"
WORKSPACE_COMMANDS = "desktop:chrome"
INVITATIONS = "session:invite"
# The variable a session joins the workspace of an invitation with, at startup.
JOIN_INVITATION = "TILO_SHELL_JOIN_INVITATION_FILE"
# How long a workspace a person joined may take to reach them: two devices on one machine, so this
# is the join's own work, not a network's round trip.
JOINING_BOUND = 240.0


def workspaces(session: Session) -> dict[str, dict]:
    """The workspaces this session's shell holds, each by its durable id."""
    tree = (session.state_dump() or {}).get("workspace_tree") or {}
    return {workspace["id"]: workspace for workspace in tree.get("workspaces") or []}


def front_workspace(session: Session) -> dict | None:
    """The workspace in front on this session's shell."""
    tree = (session.state_dump() or {}).get("workspace_tree") or {}
    held = workspaces(session)
    front = tree.get("active")
    for workspace in held.values():
        if workspace.get("id") == front:
            return workspace
    return next(iter(held.values()), None)


def active_held(state: dict) -> str | None:
    """The shell and its workspace service must agree in the same reading."""
    if (state.get("chrome") or {}).get("session_locked") is not False:
        return None
    tree = state.get("workspace_tree") or {}
    active = tree.get("active")
    if (active and any(row["id"] == active for row in tree.get("workspaces") or [])
            and any(row["workspace"] == active for row in state.get("held_workspaces") or [])):
        return active
    return None


def make_shared_workspace(host: Session) -> str:
    """The first workspace is personal. Make one from the bar and wait for it to be held."""
    def initial():
        state = host.state_dump()
        if active_held(state):
            return {row["id"] for row in state["workspace_tree"]["workspaces"]}
        return None

    before = until("the host's first workspace", initial)
    answer = host.invoke(SHELL, WORKSPACE_COMMANDS, "new-workspace", {})
    if not isinstance(answer, dict) or set(answer) != {"Completed"}:
        raise Failed("the shell did not complete making a workspace")

    def founded():
        state = host.state_dump()
        active = active_held(state)
        if not active or active in before:
            return None
        added = {row["id"] for row in state["workspace_tree"]["workspaces"]} - before
        if added != {active}:
            raise Failed("more than one workspace appeared while making the shared workspace")
        return active

    return until("the host to hold its new workspace in front", founded)


def identity_record(state: Path) -> Path:
    """The person's active identity record, resolved the way the product resolves it
    (`tilo_identity::store::account_active_identity_path`): each account keeps its own store under
    the profile's identity directory, the `active` selector names the record, else the legacy
    `primary.json`. The account is the one the session runs as, which is the caller's own unless
    it started the session as another (real_apps.session_account)."""
    account = session_account()
    uid = account.pw_uid if account is not None else os.getuid()
    store = state / "config/tilo/identity/accounts" / str(uid)
    selector = store / "active"
    named = selector.read_text().strip() if selector.is_file() else ""
    return store / f"{named or 'primary'}.json"


def name_person(state: Path, name: str) -> None:
    """Give the person whose state `state` is the profile name `name`, in their active identity
    record, where their own card's rename keeps it."""
    record = identity_record(state)
    held = json.loads(record.read_text())
    held["display_name"] = name
    record.write_text(json.dumps(held))


def owner_of(workspace: dict) -> str | None:
    """The person who governs a workspace, as its policy names them."""
    owner = (workspace.get("policy") or {}).get("owner")
    return owner if isinstance(owner, str) and owner else None


def members_of(workspace: dict) -> list[str]:
    """Everyone the workspace's policy names besides its owner."""
    members = (workspace.get("policy") or {}).get("members") or {}
    return sorted(members) if isinstance(members, dict) else []


def invitation(host: Session, expected: str | None = None) -> str:
    """The link the host makes into the workspace in front, through the device's own action: the
    invitation resource's verb, named by its address and found in the catalogue whoever lists it."""
    row = until("the desktop to offer making an invitation",
                lambda: next((row for row in host.actions("")
                              if address(row) == (INVITATIONS, "issue-invitation")), None))
    if expected is not None and active_held(host.state_dump()) != expected:
        raise Failed("the host left the shared workspace before inviting")
    args = {"role": "editor", "expires_in_seconds": 3600}
    if expected is not None:
        # A switch between the last reading and dispatch must not redirect the invitation.
        args["workspace"] = expected
    answer = host.invoke_row(row, args)
    issued = (answer.get("Completed") or {}).get("output", {}).get("value") or {}
    link = issued.get("link")
    if not link:
        raise Failed(f"the shell made no invitation: {json.dumps(answer)[:1500]}")
    return link


def stand_in(session: Session, workspace: str) -> None:
    """Put the shell in `workspace`, as a person switching to the workspace does, and wait for it: a
    session says where its person is only in the workspace it is in front of."""
    front = front_workspace(session)
    if front is None or front["id"] != workspace:
        session.invoke(SHELL, WORKSPACE_COMMANDS, "switch-workspace", {"workspace": workspace})
    until(f"the shell on {session.tag} to stand in the workspace",
          lambda: (now["id"] if (now := front_workspace(session)) and now["id"] == workspace
                   else None), 60, 0.25)


def device_identity(session: Session) -> str:
    """A digest of this session's device identity: a person's own computers share a person, two
    people's never do."""
    digest = hashlib.sha256()
    for path in sorted((session.state / "identity").rglob("*")):
        if path.is_file():
            digest.update(str(path.relative_to(session.state)).encode())
            digest.update(path.read_bytes())
    return digest.hexdigest() if (session.state / "identity").is_dir() else ""


@contextlib.contextmanager
def joined(
    out: Path,
    *,
    apps: str = "notes",
    tapps: Callable[[Path], list[Path]] | None = None,
    build_first: bool = False,
    new_workspace: bool = False,
    remote: str | None = None,
    names: tuple[str, str] | None = None,
) -> Iterator[tuple[Session, Session, str, str]]:
    """The host's session and the peer's, in one workspace, both in it.

    `out` is the run directory: each session's state, its log and the invitation go under it.
    `new_workspace` starts with clean profiles and creates a shared workspace before inviting.
    `tapps` builds what both sessions install besides `apps`, from the host's prepared state, so an
    app that is not the tree's own signed package is installed by both. What is yielded is the two
    sessions, the workspace's id, and the link the peer came in by; both
    sessions are stopped on the way out. `names` are the host's and the peer's profile names, as
    each person's own card keeps the name they gave; without them each goes by their account's.
    """
    out = Path(out).resolve()
    if new_workspace and any((out / side).exists() for side in ("host", "peer")):
        raise Failed("a new shared workspace needs a fresh run directory")
    if build_first:
        build(apps=apps, remote=remote)
    if not (BUILD / "bin/tilo-session").is_file():
        raise Failed(f"no session build in {BUILD}: pass build_first, or build "
                     "dist/dev/nested-session-build.sh")
    host, peer = Session(out / "host"), Session(out / "peer")
    try:
        for session in (host, peer):
            prepare(session.state, apps=apps)
        # A person's identity is made as their session first starts: each is named once it is.
        for session, name in zip((host, peer), names or ()):
            session.start(apps=apps, fresh=True, out=out, tag="naming")
            session.stop()
            name_person(session.state, name)
        installed = tapps(host.state) if tapps is not None else None
        host.start(apps=apps, fresh=True, out=out, tag="host", tapps=installed)
        if new_workspace:
            workspace = make_shared_workspace(host)
        else:
            front = front_workspace(host)
            if front is None:
                raise Failed("the host's shell holds no workspace to invite into")
            workspace = front["id"]
        link = invitation(host, workspace if new_workspace else None)
        invitation_path = out / "invitation.txt"
        invitation_path.write_text(link)
        peer.start(apps=apps, fresh=True, out=out, tag="peer", tapps=installed,
                   env={JOIN_INVITATION: str(invitation_path)})
        until("the peer to show the host's workspace in its tree",
              lambda: workspace in workspaces(peer), JOINING_BOUND, 0.5)
        for session in (host, peer):
            stand_in(session, workspace)
        if new_workspace:
            until("both devices to hold the shared workspace in front",
                  lambda: all(active_held(device.state_dump()) == workspace
                              for device in (host, peer)), JOINING_BOUND, 0.5)
        yield host, peer, workspace, link
    except Exception:
        # Both desktops as they stood when a step failed.
        for session in (host, peer):
            with contextlib.suppress(Exception):
                session.snapshot(out / f"{session.tag}-failed.png")
        raise
    finally:
        for session in (peer, host):
            session.stop()
