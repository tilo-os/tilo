#!/usr/bin/env python3
"""The Nextcloud a story meets, and the account Ada adds from the shell's Settings.

`connect_account` is what a person does in the shell: Settings' Accounts page,
the Nextcloud provider, the server's address and Continue. Settings opens the
server's sign-in page in Tilo's Browser, where Ada signs in and grants this
device access on Nextcloud's own pages, and Settings then keeps the account.
The page is used through the Browser's own page actions (it finds a control by
what it is named, fills it, presses it), on the page the Browser shows.

The server's own state is read the way another client would: a calendar's
events over CalDAV, a file written over WebDAV. Every wait is decided by what
the shell draws (its controls' accessible names), by what the Browser's page
says, or by the server's state, never by what an action answered.
"""

from __future__ import annotations

import html
import json
import re
import time
import urllib.error
import urllib.parse
import urllib.request

from story import Failed, until

from real_apps import address, checked_output, invocation, live_listing, window_workspace

# How long a page of the server may take to answer, on a server on the check's own loopback.
PAGE_SECONDS = 30.0


class SignInFailed(Exception):
    """The server did not take what a client asked of it."""


def _basic(user: str, password: str) -> str:
    import base64
    return "Basic " + base64.b64encode(f"{user}:{password}".encode()).decode()


def _http(method: str, url: str, auth: str, *, body: str | None = None,
          headers: dict | None = None) -> tuple[int, str]:
    request = urllib.request.Request(url, data=body.encode() if body is not None else None,
                                     method=method, headers={"Authorization": auth,
                                                             **(headers or {})})
    try:
        with urllib.request.urlopen(request, timeout=PAGE_SECONDS) as answer:
            return answer.status, answer.read().decode(errors="replace")
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode(errors="replace")


def calendar_entries(base: str, who: str, password: str) -> list[str]:
    """Everything a calendar of `who` holds on the server, as its raw iCalendar
    texts: what an invitation delivered to that person would be among. `base`
    is the server's CalDAV root (`…/remote.php/dav`)."""
    auth = _basic(who, password)
    home = f"{base}/calendars/{who}/"
    status, xml = _http(
        "PROPFIND", home, auth, headers={"Depth": "1", "Content-Type": "application/xml"},
        body='<?xml version="1.0" encoding="utf-8"?>'
             '<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/></d:prop></d:propfind>')
    if status // 100 != 2:
        return []
    parts = urllib.parse.urlsplit(home).path.rstrip("/").split("/")
    hrefs = [html.unescape(href) for href in re.findall(r"<d:href>([^<]+)</d:href>", xml)]
    entries: list[str] = []
    for href in hrefs:
        # The calendars of the home, never the home itself: a depth-1 listing
        # has both, and only a calendar (or an inbox) answers a calendar-query.
        if not href.endswith("/") or len(href.rstrip("/").split("/")) <= len(parts):
            continue
        status, body = _http(
            "REPORT", urllib.parse.urljoin(base, href), auth,
            headers={"Depth": "1", "Content-Type": "application/xml"},
            body='<?xml version="1.0" encoding="utf-8"?>'
                 '<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">'
                 "<d:prop><d:getetag/><c:calendar-data/></d:prop>"
                 '<c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="VEVENT"/>'
                 "</c:comp-filter></c:filter></c:calendar-query>")
        if status // 100 != 2:
            continue
        # The server names the calendar-data in whatever prefix it answers with
        # (`cal:` here), never the one the query wrote.
        for data in re.findall(r"<(?:\w+:)?calendar-data[^>]*>([\s\S]*?)</(?:\w+:)?calendar-data>",
                               body):
            entries.append(html.unescape(data))
    return entries


def change_file(files: str, path: str, text: str, user: str, password: str) -> None:
    """Write `path` in Ada's Nextcloud, as another Nextcloud client would."""
    status, body = _http("PUT", f"{files}/{path}", _basic(user, password),
                         body=text, headers={"Content-Type": "text/plain"})
    if status // 100 != 2:
        raise SignInFailed(f"changing {path} in Nextcloud answered {status}: {body[:300]}")


# -- what a person does in the shell's Settings --

# The Accounts page in Settings' sidebar, by the name it draws.
ACCOUNTS = "Accounts"
# The page's Add an account menu, and the provider its menu offers.
ADD_ACCOUNT = "Add an account"
NEXTCLOUD = "Nextcloud"
# The sign-in form's server field and its finish.
SERVER_FIELD = "Server address"
CONTINUE = "Continue"
# The account's calendars are chosen from its row's More menu, named after the
# user the account signs in as. The row's one button browses files; the menu
# holds the rest. The conformance suite's seed gives Ada a calendar named this
# (servers.sh).
ACCOUNT_MORE = "More for {user}"
CONNECT_CALENDARS = "Choose calendars"
SHOW = "Show"
HIDE = "Hide"
DONE = "Done"
SEEDED_CALENDAR = "Personal"


def kept_calendars(one) -> list[dict]:
    """The calendars kept for an account on `one`'s computer, as its account
    store holds them: the calendars the Calendar app reads, each with whether
    it shows there."""
    store = one.state / "config/tilo/accounts/store.json"
    try:
        kept = json.loads(store.read_text())
    except (OSError, json.JSONDecodeError):
        return []
    found: list[dict] = []
    for account in kept.get("accounts") or []:
        config = account.get("config") or {}
        for calendars in (config.get("calendars"),
                          (config.get("calendar") or {}).get("calendars")):
            found.extend(calendar for calendar in calendars or []
                         if isinstance(calendar, dict) and calendar.get("name"))
    return found


def kept_calendar_names(one) -> list[str]:
    """The calendars kept on `one`'s computer, as its account store holds them."""
    return [calendar["name"] for calendar in kept_calendars(one)]


def kept_calendar_shows(one, name: str) -> bool | None:
    """Whether the calendar `name` shows in Calendar, as `one`'s store keeps it."""
    return next((bool(calendar.get("visible")) for calendar in kept_calendars(one)
                 if calendar.get("name") == name), None)


def open_accounts(one) -> None:
    """Open Settings' Accounts page in `one`'s shell, as a person finds it.

    The page sits below the part of the sidebar a window this size shows, so
    the press is delivered to the row itself, by the name it is drawn under,
    rather than to a point past the window's bottom edge."""
    one.session.launch("settings")
    one.session.answering("settings", deadline=180)
    until("the Accounts row of Settings' sidebar", lambda: one.target(ACCOUNTS), 60, 0.25)
    one.session.click_named(ACCOUNTS)
    until("the Accounts page", lambda: one.shows(ADD_ACCOUNT), 30, 0.25)


def press_settled(one, name: str, what: str, deadline: float = 30.0) -> dict:
    """Press the control `name` once it has stopped moving.

    A surface that is arriving lays its controls out over a few frames: a press
    at the place a field stood a frame ago lands on the field above it, which is
    how an address typed into the server field once went to the display name."""
    def still():
        first = one.target(name)
        if first is None:
            return None
        time.sleep(0.2)
        second = one.target(name)
        return second if second and second.get("rect") == first.get("rect") else None

    target = until(f"{what} to settle", still, deadline, 0.05)
    x, y, width, height = target["rect"]
    one.session.click_at(x + width / 2, y + height / 2)
    return target


def type_into(one, field: str, text: str, what: str) -> None:
    """Type `text` into the field `field` in `one`'s shell, and read it back off
    the session's own clipboard: a field's value is not drawn as a control's
    name, so the person's copy of it is the shell's word that the keys landed."""
    for _ in range(3):
        press_settled(one, field, f"the {field} field")
        one.session.chord("Control", "a")
        one.session.type(text)
        one.session.chord("Control", "a")
        one.session.chord("Control", "c")
        try:
            until("the field's text on the shell's clipboard",
                  lambda: one.session.state_dump().get("clipboard") == text, 5, 0.1)
            return
        except Failed:
            continue
    raise Failed(f"{what} did not reach the {field} field; the shell holds "
                 f"{one.session.state_dump().get('clipboard')!r} on its clipboard, and offers "
                 f"{json.dumps(one.names()[:80])}")


# Tilo's Browser, and the row its page's actions are offered on.
BROWSER = "so.tilo.browser"
PAGE = "tl.so.tilo.browser.Page"
# What Nextcloud's pages say, by the page: the one a sign-in opens on, its login form, the page
# that grants this device access, and the one that says it is done.
CONNECT_PAGE = ("Connect to your account",)
LOGIN_FORM = ("Account name or email", "Login or email", "Username or email")
GRANT_PAGE = ("Grant access",)
CONNECTED_PAGE = ("Account connected", "now be connected")
SIGN_IN_STEPS = CONNECT_PAGE + LOGIN_FORM + GRANT_PAGE + CONNECTED_PAGE


def page_owner(one, operation):
    """Bind the visible Browser to the held layout and the current person.

    Only fixed stages may leave this check. Window titles, layout ids and
    control failures can contain private data even before the first page read.
    """
    check = "missing Browser window"
    try:
        session = one.session
        windows = session.windows(BROWSER)
        if not isinstance(windows, list) or not windows:
            raise _UnverifiedPage(check)
        if len(windows) != 1:
            raise _UnverifiedPage("ambiguous Browser windows")
        window, = windows
        check = "unverified Browser window identity"
        if window["app_id"] != BROWSER:
            raise _UnverifiedPage(check)
        if window["active"] is not True:
            raise _UnverifiedPage("Browser window not focused")
        check = "Browser surface not visible"
        surface = window["surface"]
        if surface["mapped"] is not True or surface["covered_by"] != []:
            raise _UnverifiedPage(check)
        # The page host answers an outline independently of the compositor's
        # next buffer. Keep the stricter presentation check for interactions.
        if operation != "read-page" and (surface["buffer"]["attached"] is not True
                                         or surface["clip"] is not None):
            raise _UnverifiedPage(check)
        check = "unverified Browser workspace binding"
        state = session.state_dump()
        workspace = window_workspace(session, window, state=state)
        check = "missing Browser reader"
        own = state["peers"]["own"]
        actor = own["publisher"], own["user"]
        if own["agent"] is not False or not all(isinstance(part, str) and part.strip() for part in actor):
            raise _UnverifiedPage(check)
        check = "missing Browser page binding"
        return workspace, window["resource"], window["item"], actor, window["window"], window["tab"]
    except _UnverifiedPage:
        raise
    except (Failed, KeyError, TypeError, AttributeError, ValueError, IndexError):
        raise _UnverifiedPage(check) from None


def page_action(one, operation: str, owner=None) -> dict | None:
    """Resolve the exact page in view. A package, a matching title or a sibling cannot stand in."""
    if owner is None:
        owner = page_owner(one, operation)
    workspace, shown, item = owner[:3]
    peer, rows = live_listing(one.session, BROWSER, workspace)
    # Only the observation uses Browser's ordinary read. Never translate a legacy
    # sign-in command into another operation by spelling or by its display label.
    verb = "read_page" if operation == "read-page" else operation
    # Device-local pages leave both layout fields null. The running page host
    # publishes this verb only on its own page, never on a sibling or a closed
    # page. Require that unique offer even when the layout also names the page.
    matches = [row for row in rows if row["app_id"] == BROWSER and row["provider"] == peer
               and (at := address(row)) and at[1] == verb]
    if not matches:
        return None
    if len(matches) != 1:
        raise Failed("expected one action from the live Browser page")
    row, = matches
    action = row["action"]
    resource = action["address"]["resource"]
    contract = action["contract"]
    if (not isinstance(resource, str)
            or not re.fullmatch(r"tl:so\.tilo\.browser:[^/\s]+(?:/[^/\s]+)*", resource)
            # Browser's root is a Browser, never the Page that offers read_page.
            or re.fullmatch(r"tl:so\.tilo\.browser:root-[^/]+", resource)
            or shown not in (None, resource) or item not in (None, resource)
            or row["resource"]["id"] != resource or row["resource"]["kind"] != PAGE
            or action["resource_kind"] != PAGE
            or action["semantic_identity"] != {"kind": PAGE, "key": resource}
            or not isinstance(contract["tags"], list) or "window:page" not in contract["tags"]
            or contract["availability"]["state"] != "available"):
        raise Failed("the Browser action does not belong to this page")
    if verb == "read_page" and (
            action["kind"] != "Document" or action["locus"] != "ClientLocal"
            or contract["kind"] != "read" or contract["confirmation"]["mode"] != "none"
            or not isinstance(action["params"], list)
            or any(param.get("required", False) is not False for param in action["params"])):
        raise Failed("expected an ordinary Browser page read")
    if page_owner(one, operation) != owner:
        raise Failed("the Browser page or its action changed")
    return row


class _UnverifiedPage(Failed):
    """Only the fixed name of the failed check may reach the story report."""

    def __init__(self, check: str):
        super().__init__("no verified reply from the current Browser page")
        self.check = check


def on_page(one, operation: str, args: dict | None = None):
    """Use only the current page. An observation returns its outline alone."""
    if operation in ("fill-page-secret", "fill_page_secret"):
        raise Failed("Browser requires a protected item reference")
    if operation not in {"read-page", "find-page-element", "click-page", "fill-page", "press-page"}:
        raise Failed("unknown Browser operation")
    if operation == "read-page" and args is not None:
        raise Failed("expected a page outline without arguments")
    owner = page_owner(one, operation)
    check = "unverified Browser page control"
    try:
        if operation == "read-page":
            # The caller already polls for the page's words within its own deadline.
            check = "unverified live Browser page action"
            row = page_action(one, operation, owner)
            if row is None:
                check = "no page read offered"
                raise Failed("no page read is offered")
        else:
            row = until("the Browser page control",
                        lambda: page_action(one, operation, owner), 60, 0.5)
        check = "no matching completed Browser reply"
        request = invocation(row["provider"], *address(row), args or {}, 10000)
        answer = checked_output(one.session, request, "Browser page")["value"]
        check = "unsuccessful Browser reply"
        if answer["ok"] is not True:
            raise Failed("Browser refused the page action")
        if operation == "read-page":
            check = "could not reverify the Browser page"
            if page_action(one, operation, owner) != row:
                raise Failed("the Browser page changed during the read")
            check = "missing or invalid Browser page outline"
            if not isinstance(answer["outline"], str):
                raise Failed(check)
            return answer["outline"]
        return answer
    except (Failed, KeyError, TypeError, AttributeError, ValueError, IndexError):
        # A refusal and the page itself can both contain private text.
        if operation == "read-page":
            raise _UnverifiedPage(check) from None
        raise Failed("no verified reply from the current Browser page") from None


def page_says(one) -> str:
    """What the page actually says, without titles, addresses or error messages."""
    try:
        return on_page(one, "read-page")
    except Failed:
        return ""


def page_shown(one) -> str:
    """Describe the observation without recording private page content."""
    return "no recognized sign-in step" if page_says(one) else "no verified Browser page outline"


def says_any(said: str, words: tuple[str, ...]) -> bool:
    return any(word.lower() in said.lower() for word in words)


def element(one, role: str | None, name: str) -> str:
    """The page's control named `name` (of `role`), found by what it says: the element the
    Browser's other page actions take."""
    found = on_page(one, "find-page-element",
                    {**({"role": role} if role else {}), "name": name})
    ref = isinstance(found, dict) and found.get("element")
    if not ref:
        raise Failed("the Browser page has no matching control")
    return ref


def wait_for_sign_in_page(one) -> str:
    """Report the last poll. A new read after the deadline can see a different page."""
    last = "no Browser page observation"

    def nextclouds_page():
        nonlocal last
        try:
            said = on_page(one, "read-page")
        except _UnverifiedPage as error:
            last = error.check
            return None
        last = "no recognized sign-in step" if said else "empty Browser page outline"
        return said if says_any(said, SIGN_IN_STEPS) else None

    try:
        return until("Nextcloud's sign-in page in Tilo's Browser", nextclouds_page, 60, 1.0)
    except Failed:
        raise Failed(f"Could not verify the Nextcloud sign-in page ({last})") from None


def signs_in_on_the_page(story, one, user: str) -> None:
    """Ada signs in on Nextcloud's page in Tilo's Browser, and grants this device access.

    The page is read after each press, and what it says decides what she does next: the page a
    sign-in opens on asks her to log in, the login form takes her account name and password, and
    the grant page asks whether this device may have access."""
    # The address names the server before its page has drawn anything: what the page says decides.
    said = wait_for_sign_in_page(one)
    story.note("nextcloud-login-page", "recognized sign-in step")
    pressed: list[str] = []
    for _ in range(6):
        if says_any(said, CONNECTED_PAGE):
            story.note("nextcloud-approved", {"pressed": pressed})
            return
        if says_any(said, GRANT_PAGE):
            on_page(one, "click-page", {"element": element(one, "button", GRANT_PAGE[0])})
            pressed.append("Grant access")
        elif says_any(said, LOGIN_FORM):
            name = next(word for word in LOGIN_FORM if word.lower() in said.lower())
            on_page(one, "fill-page", {"element": element(one, "textbox", name), "text": user})
            secret = element(one, None, "Password")
            # The legacy account flow has no protected item reference. Never
            # pass its text into a page command, even when that command refuses.
            on_page(one, "fill-page-secret", {"element": secret})
            on_page(one, "press-page", {"key": "Enter", "element": secret})
            pressed.append("Log in")
        elif says_any(said, CONNECT_PAGE):
            on_page(one, "click-page", {"element": element(one, "button", "Log in")})
            pressed.append("Connect")
        else:
            raise Failed("unrecognized Nextcloud sign-in step")
        before = said

        def moved_on():
            # The sign-in's page closes itself once Nextcloud gave this device its password: the
            # page saying so may be gone before it is read.
            if not one.window_rect(BROWSER):
                return CONNECTED_PAGE[0]
            now = page_says(one)
            return now if now != before and says_any(now, SIGN_IN_STEPS) else None

        said = until("Nextcloud's next page in Tilo's Browser", moved_on, PAGE_SECONDS, 0.5)
    raise Failed(f"Nextcloud never confirmed the connection after {pressed}")


def kept_accounts(one) -> list[dict]:
    """The Nextcloud accounts `one`'s computer keeps, as its account store holds them."""
    store = one.state / "config/tilo/accounts/store.json"
    try:
        kept = json.loads(store.read_text())
    except (OSError, json.JSONDecodeError):
        return []
    return [account for account in kept.get("accounts") or []
            if account.get("type_id") == "nextcloud"]


def sign_in_page_closes(one) -> None:
    """The sign-in's page in Tilo's Browser closes by itself once the sign-in is over: Ada never
    closes a page that did its job, and nothing offers to undo a close she did not make."""
    try:
        until("the sign-in's page in Tilo's Browser to close by itself",
              lambda: not one.window_rect(BROWSER), 30, 0.25)
    except Failed as error:
        raise Failed(f"Settings keeps the account, but the sign-in's page in Tilo's Browser "
                     f"stayed open ({page_shown(one)})") from error
    undo = [name for name in one.names() if name.endswith(" closed")]
    if undo:
        raise Failed(f"the sign-in's page closed, and the shell says {undo}, as if Ada had "
                     f"closed it")


def connect_account(story, one, server: str, user: str, password: str,
                    calendar: bool = False) -> None:
    """Ada adds her Nextcloud account in the shell's Settings, and signs in and grants this
    device access on the server's page in Tilo's Browser. `calendar` also connects the
    calendars she keeps there, choosing them from what the server lists. The step is decided by
    what Settings shows when it settles and what her computer keeps: the account listed and
    kept, or the product's own words for why it is not."""
    open_accounts(one)
    press_settled(one, ADD_ACCOUNT, "the page's Add an account menu")
    press_settled(one, NEXTCLOUD, "Nextcloud among the providers Settings adds")
    until("the Nextcloud sign-in form", lambda: one.target(SERVER_FIELD), 30, 0.2)
    type_into(one, SERVER_FIELD, server, "the server's address")
    story.note("settings-controls", one.targets())
    press_settled(one, CONTINUE, "the sign-in form's Continue")
    signs_in_on_the_page(story, one, user)

    # Nextcloud's flow answers the app's poll with the app password; Settings
    # keeps the account and lists it. A person sees the account on the page.
    until("the Nextcloud account listed in Settings, by the user it signs in as",
          lambda: one.target(user) or next(
              (t for t in one.targets()
               if (t.get("identity") or "").startswith("settings.account:")), None),
          60, 0.25)
    try:
        kept = until("the Nextcloud account kept on Ada's computer", lambda: kept_accounts(one),
                     30, 0.25)
    except Failed as error:
        raise Failed(f"Settings lists a Nextcloud account, but Ada's computer keeps none: "
                     f"{error}") from error
    story.note("nextcloud-account-kept",
               [{key: account.get(key) for key in ("id", "type_id", "label")} for account in kept])
    sign_in_page_closes(one)
    if not calendar:
        return
    # Choose calendars finds its calendars, all shown; Hide takes one out and Show puts it back.
    def choose() -> None:
        press_settled(one, ACCOUNT_MORE.format(user=user), "the calendar account row's More menu")
        until("the account's menu open", lambda: one.target(CONNECT_CALENDARS), 15, 0.2)
        press_settled(one, CONNECT_CALENDARS, "the account menu's Choose calendars")

    def row_button(button: str):
        rows = [t["rect"] for t in one.targets() if t.get("name") == SEEDED_CALENDAR and t.get("rect")]
        return next((b for b in one.targets() if b.get("name") == button and b.get("rect")
                     and any(abs(b["rect"][1] + b["rect"][3] / 2 - r[1] - r[3] / 2) < 24 for r in rows)), None)

    def press_row_button(button: str) -> None:
        (x, y, width, height) = until(f"the {SEEDED_CALENDAR} row's {button}",
                                      lambda: row_button(button), 30, 0.25)["rect"]
        one.session.click_at(x + width / 2, y + height / 2)

    if SEEDED_CALENDAR in kept_calendar_names(one):
        raise Failed(f"Settings kept {SEEDED_CALENDAR} before the person chose it")
    choose()
    until("the server's calendars, the seed's among them", lambda: row_button(HIDE), 60, 0.25)
    press_settled(one, DONE, "the calendar choice's Done")
    until(f"{SEEDED_CALENDAR} kept and shown in Calendar", lambda: kept_calendar_shows(one, SEEDED_CALENDAR) is True, 30, 0.25)
    choose()
    press_row_button(HIDE)
    press_settled(one, DONE, "the calendar choice's Done")
    until(f"{SEEDED_CALENDAR} hidden from Calendar", lambda: kept_calendar_shows(one, SEEDED_CALENDAR) is False, 15, 0.25)
    choose()
    press_row_button(SHOW)
    press_settled(one, DONE, "the calendar choice's Done")
    until(f"{SEEDED_CALENDAR} shown in Calendar again", lambda: kept_calendar_shows(one, SEEDED_CALENDAR) is True, 15, 0.25)
    story.note("calendars-kept", kept_calendars(one))
