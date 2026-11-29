"""A visa startup's backend, one agent per applicant, end to end.

The backend holds one server key (`TILO_API_KEY`, all workspaces, no
expiry) and sends the API's calls to it (`TILO_API_URL`). It makes a
workspace per applicant, puts an applicant's passport and application form
into theirs and mints a key that reaches that workspace alone. The
applicant's agent, with only that key, fills the form in PDF Viewer and writes
a cover letter in Writer. The backend then invites the startup's ops person,
another person, as a reviewer of Jane's workspace: they follow the link, sign
in, and with a key of their own read what the agent did, who did it, and take
it back.

    TILO_API_URL=https://api.tilo.sh TILO_API_KEY=tilo_sk_… python3 visa_proof.py

The proof run prints the reviewer's invitation, then the links to the form and the
letter the agent changed, which open them in their apps for the reviewer, and
asks for the key the reviewer made after following the invitation; `TILO_INVITEE` instead names an endpoint that plays the
reviewer (the `api-on-server` harness): it is posted the link and answers
the reviewer's key.

`VISA_APPLICANTS` sets how many workspaces it makes (200). With
`VISA_REVOKE_SERVER_KEY=1` it ends by revoking the server key itself, which
ends every key it minted and every session open with them: only for a key
made for this proof run.
"""

from __future__ import annotations

import asyncio
import io
import json
import os
import statistics
import struct
import sys
import time
import urllib.error
import urllib.request
import zipfile
import zlib
from typing import Any, Mapping

from tilo import Refused, Tilo, run
from tilo.types.pdf_viewer import Document

APPLICANTS = int(os.environ.get("VISA_APPLICANTS", "200"))
REVOKE_SERVER_KEY = os.environ.get("VISA_REVOKE_SERVER_KEY") == "1"
INVOCATION_TITLE = "Fill Jane Doe's visa application"
REVIEWER_EMAIL = "rosa@example.com"
FORM = "pdf-viewer/application.pdf"
# The reviewer's helper gives a reviewer 48 steps of the page drivers'
# `TILO_STEP_SECONDS` and stops one who outlasts them (the tilo.sh check's
# integration/reviewer.py); three steps more hear its answer, the person it
# stopped included, instead of timing out ahead of its page.
STEP_SECONDS = float(os.environ.get("TILO_STEP_SECONDS") or 5)
REVIEWER_SECONDS = 51 * STEP_SECONDS

FIRST = ["Jane", "Amara", "Luis", "Mei", "Omar", "Priya", "Tomas", "Yuki", "Noah", "Zara"]
LAST = ["Doe", "Okafor", "Garcia", "Chen", "Haddad", "Rao", "Novak", "Sato", "Berg", "Ali"]

TEXT_FIELDS = {"surname": "Doe", "given_names": "Jane", "passport_number": "X1234567"}
CHOICE_FIELDS = {"purpose": "Business"}
CHECKED_FIELDS = {"declaration": "Yes"}

LETTER = [
    "Dear Visa Officer,",
    "I apply for a short-stay business visa to attend meetings with our partners in Berlin.",
    "My passport, the completed application form and my itinerary are enclosed.",
    "Yours faithfully, Jane Doe",
]


def say(step: str, detail: str = "") -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {step}" + (f": {detail}" if detail else ""), flush=True)


def check(condition: Any, what: str) -> None:
    if not condition:
        raise AssertionError(what)
    print(f"    ok  {what}", flush=True)


def quantile(values: list[float], q: float) -> float:
    ordered = sorted(values)
    return ordered[round((len(ordered) - 1) * q)]


async def act(where: Any, address: str, args: Mapping[str, Any] | None = None) -> Any:
    """Run the action `address` names (`app/resource#action`) until it finished: what it produced."""
    at = address.rindex("#")
    answer = await run(where, {"path": address[:at], "action": address[at + 1 :]}, args or {})
    return answer.get("result") if isinstance(answer, Mapping) else None


async def workspaces_of(client: Tilo) -> list[Mapping[str, Any]]:
    """Every workspace the key reaches, as `account/workspaces` lists them."""
    listed = await act(client, "account/workspaces#list")
    return list((listed or {}).get("workspaces") or [])


# -- the applicant's documents ----------------------------------------------


def passport_png() -> bytes:
    """A small picture subscription in for a passport scan."""
    width, height = 64, 40
    rows = b"".join(
        b"\x00" + b"".join(bytes((40 + x * 3, 60 + y * 4, 140)) for x in range(width))
        for y in range(height)
    )

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def application_pdf() -> bytes:
    """A visa application with an AcroForm: three text fields, a choice and a checkbox."""

    def stream(dictionary: str, content: str) -> str:
        return f"{dictionary[:-2].rstrip()} /Length {len(content)} >>\nstream\n{content}\nendstream"

    widget = "/DA (/Helv 12 Tf 0 g) /F 4 /P 3 0 R"
    objects = [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R 7 0 R 8 0 R] "
        "/DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 11 0 R >> >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Annots [4 0 R 5 0 R 6 0 R 7 0 R 8 0 R] "
        "/Contents 12 0 R /Resources << /Font << /Helv 11 0 R >> >> >>",
        f"<< /Type /Annot /Subtype /Widget /FT /Tx /T (surname) /V () /Rect [200 760 520 780] {widget} >>",
        f"<< /Type /Annot /Subtype /Widget /FT /Tx /T (given_names) /V () /Rect [200 720 520 740] {widget} >>",
        f"<< /Type /Annot /Subtype /Widget /FT /Tx /T (passport_number) /V () /Rect [200 680 520 700] {widget} >>",
        "<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (purpose) /Opt [(Tourism) (Business) "
        f"(Visiting family)] /V (Tourism) /Rect [200 640 400 660] {widget} >>",
        "<< /Type /Annot /Subtype /Widget /FT /Btn /T (declaration) /V /Off /AS /Off /Rect [200 600 216 616] "
        "/F 4 /P 3 0 R /AP << /N << /Yes 9 0 R /Off 10 0 R >> >> >>",
        stream("<< /Type /XObject /Subtype /Form /BBox [0 0 16 16] >>", "0 g 3 3 10 10 re f"),
        stream("<< /Type /XObject /Subtype /Form /BBox [0 0 16 16] >>", "0 G 0.5 0.5 15 15 re S"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        stream(
            "<< >>",
            "BT /Helv 12 Tf 40 800 Td (Application for Schengen Visa) Tj 0 -36 Td (Surname) Tj "
            "0 -40 Td (Given names) Tj 0 -40 Td (Passport number) Tj 0 -40 Td (Purpose of journey) Tj "
            "0 -40 Td (I declare the above is true) Tj ET",
        ),
    ]
    out = bytearray(b"%PDF-1.7\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += f"{number} 0 obj\n{body}\nendobj\n".encode("latin-1")
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
    for offset in offsets:
        out += f"{offset:010} 00000 n \n".encode()
    out += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return bytes(out)


# -- reading answers ----------------------------------------------------------


def content_in(value: Any) -> str | None:
    """The first `tilo.content:` reference anywhere in an answer."""
    if isinstance(value, str):
        return value if value.startswith("tilo.content:") else None
    if isinstance(value, Mapping):
        value = list(value.values())
    if isinstance(value, list):
        for item in value:
            found = content_in(item)
            if found:
                return found
    return None


def values(form: Document) -> dict[str, Any]:
    """The form's values as they read now: the fields people filled, by kind."""
    fields = form.raw.get("fields") or {}
    said: dict[str, Any] = {}
    for name, text in (fields.get("form_text") or {}).items():
        said[name] = {"kind": "text", "value": text}
    for name, choice in (fields.get("form_choice") or {}).items():
        said[name] = {"kind": "choice", "value": choice}
    for name, on in (fields.get("form_checked") or {}).items():
        said[name] = {
            "kind": "checked",
            "value": {"on": on, "export": (fields.get("form_export") or {}).get(name)},
        }
    return said


def filled_expected() -> dict[str, Any]:
    """Everything the agent fills in, as `values` reads it back."""
    said = {name: {"kind": "text", "value": text} for name, text in TEXT_FIELDS.items()}
    said.update({name: {"kind": "choice", "value": choice} for name, choice in CHOICE_FIELDS.items()})
    said.update(
        {
            name: {"kind": "checked", "value": {"on": True, "export": export}}
            for name, export in CHECKED_FIELDS.items()
        }
    )
    return said


def acting_agent(version: Mapping[str, Any]) -> str | None:
    """The agent a history entry's acting tree names (`actor.by.member.agent`)."""
    actor = version.get("actor") or {}
    return ((actor.get("by") or {}).get("member") or {}).get("agent")


def acted_for(actor: Mapping[str, Any]) -> set[str]:
    """Every person an acting tree acted for, by their id."""
    people: set[str] = set()
    for acted in actor.get("for") or []:
        member = (acted.get("by") or {}).get("member") or {}
        if member.get("person"):
            people.add(member["person"])
        people |= acted_for(acted)
    return people


async def refused(call: Any) -> str:
    """How the call was refused: the refusal's code, or `allowed`."""
    try:
        await call
    except Refused as error:
        return f"{error.code}: {error.message}"
    return "allowed"


def beyond(refusal: str) -> bool:
    """Whether `refusal` is the API saying the key does not reach that far."""
    return any(refusal.startswith(code) for code in ("beyond_scope", "not_permitted"))


async def reviewer_accepts(link: str) -> dict[str, Any]:
    """The reviewer follows `link` and makes a key of their own: `{key, person, joined}`."""
    invitee = os.environ.get("TILO_INVITEE")
    if not invitee:
        print(f"Reviewer: open {link}, sign in, then create a key.", flush=True)
        key = (await asyncio.to_thread(input, "The reviewer's key: ")).strip()
        return {"key": key, "person": None, "joined": {"role": "editor"}}

    def post() -> dict[str, Any]:
        request = urllib.request.Request(
            invitee,
            data=json.dumps({"link": link}).encode(),
            headers={"content-type": "application/json"},
        )
        try:
            with urllib.request.urlopen(request, timeout=REVIEWER_SECONDS) as answer:
                return json.load(answer)
        except urllib.error.HTTPError as error:
            said = json.load(error) if error.headers.get_content_type() == "application/json" else {}
            raise SystemExit(said.get("error") or f"the reviewer did not get in ({error.code}): {error.reason}") from error
        except TimeoutError as error:
            raise SystemExit(
                f"the reviewer did not get in: its helper did not answer in {REVIEWER_SECONDS:.0f} s"
            ) from error

    return await asyncio.to_thread(post)


# -- the proof ----------------------------------------------------------------


async def make_workspaces(backend: Tilo) -> list[Mapping[str, Any]]:
    say(f"1. The backend makes {APPLICANTS} applicant workspaces with its one server key")
    made, timings = [], []
    for index in range(APPLICANTS):
        name = f"Applicant: {FIRST[index % 10]} {LAST[index // 10 % 10]}"
        if index >= 100:
            name += f" ({index // 100 + 1})"
        began = time.perf_counter()
        answer = await act(backend, "account/workspaces#create", {"name": name})
        made.append(answer["workspace"])
        timings.append(time.perf_counter() - began)
    p50, p95 = quantile(timings, 0.5), quantile(timings, 0.95)
    # Said before the list is read: a list that fails still says how the makes went.
    say(
        "   timings",
        f"create p50 {p50 * 1000:.0f} ms, p95 {p95 * 1000:.0f} ms, max {max(timings) * 1000:.0f} ms, "
        f"mean {statistics.mean(timings) * 1000:.0f} ms",
    )
    began = time.perf_counter()
    listing = await workspaces_of(backend)
    listed = time.perf_counter() - began
    ids = {workspace["id"] for workspace in listing}
    say("   listing", f"{len(ids)} in {listed * 1000:.0f} ms")
    check(len({workspace["id"] for workspace in made}) == APPLICANTS, f"{APPLICANTS} distinct workspaces, no cap")
    check(all(workspace["id"] in ids for workspace in made), "every one of them is listed")
    check(p95 < 2.0, f"making one stays fast (p95 {p95 * 1000:.0f} ms < 2 s)")
    check(listed < 5.0, f"listing them stays fast ({listed * 1000:.0f} ms < 5 s)")
    return made


async def main() -> int:
    url = os.environ.get("TILO_API_URL", "https://api.tilo.sh")
    say("API", url)
    backend = Tilo()

    made = await make_workspaces(backend)
    jane, other = made[0], made[1]
    check(jane["name"] == "Applicant: Jane Doe", f"the first is {jane['name']!r}")

    say("2. The backend puts Jane's documents into her workspace and mints her agent's key")
    ws = backend.workspace(jane["id"])
    passport_bytes, form_bytes = passport_png(), application_pdf()
    passport = await ws.upload(passport_bytes)
    application = await ws.upload(form_bytes)
    say("   uploaded", f"passport.png {passport}, application.pdf {application}")
    check(passport.startswith("tilo.content:") and application.startswith("tilo.content:"), "both are content")
    minted = await act(
        backend, "account/keys#mint", {"workspace": jane["id"], "name": "Jane Doe's agent"}
    )
    say("   minted", f"{minted['name']!r} for {minted['workspace']}")
    check(minted["workspace"] == jane["id"], "the key names Jane's workspace")
    check(minted["token"] and minted["token"] != os.environ.get("TILO_API_KEY"), "it is a key of its own")

    say("3. Jane's agent, with only the minted key, fills the form and writes the letter")
    agent = Tilo(key=minted["token"], url=url)
    aws = agent.workspace(jane["id"])
    check(await aws.download(passport) == passport_bytes, "the agent reads the passport the backend put there")
    async with aws.invocation(INVOCATION_TITLE) as group:
        opened = await act(
            aws, "pdf-viewer#open_source", {"address": application, "name": "application.pdf"}
        )
        say("   opened", str(opened)[:200])
        form = Document(aws, FORM)
        await form.load()
        await form.read_fields()
        for name, text in TEXT_FIELDS.items():
            await act(aws, f"{FORM}#fill_field", {"name": name, "text": text})
        for name, choice in CHOICE_FIELDS.items():
            await act(aws, f"{FORM}#choose_field", {"name": name, "choice": choice})
        for name, export in CHECKED_FIELDS.items():
            await act(aws, f"{FORM}#check_field", {"name": name, "on": True, "export": export})
        await form.refresh()
        filled = values(form)
        say("   filled", str(filled))
        expected = filled_expected()
        check(
            all(filled.get(name) == value for name, value in expected.items()),
            "every field has what the agent set",
        )

        await act(aws, "word-processor#open")
        for paragraph in LETTER:
            await act(aws, "word-processor#append_paragraph", {"text": paragraph})
        exported = await act(aws, "word-processor#export_document", {"format": "docx"})
        letter_ref = content_in(exported)
        check(letter_ref, f"Writer exports the letter as content ({letter_ref})")
    check(group.invocations, f"the group gathered the agent's {len(group.invocations)} calls")
    form_link = (await act(aws, f"{FORM}#share-link"))["url"]
    say("   links", ", ".join(group.links))
    check(form_link in group.links, f"the group hands over the link to the form it filled ({form_link})")
    letter = await ws.download(letter_ref)
    check(letter.startswith(b"PK"), f"the backend downloads a Word file ({len(letter)} bytes)")
    with zipfile.ZipFile(io.BytesIO(letter)) as docx:
        body = docx.read("word/document.xml").decode("utf-8")
    check("Dear Visa Officer" in body and "Jane Doe" in body, "the letter holds what the agent wrote")

    say("4a. Scope: the minted key reaches Jane's workspace and nothing else")
    elsewhere = await refused(agent.workspace(other["id"]).list_resources())
    check(elsewhere != "allowed", f"another applicant's workspace refuses it ({elsewhere})")
    upload_elsewhere = await refused(agent.workspace(other["id"]).upload(b"x"))
    check(upload_elsewhere != "allowed", f"it puts nothing into another applicant's workspace ({upload_elsewhere})")
    listed = await workspaces_of(agent)
    say("   listed", ", ".join(workspace["name"] for workspace in listed))
    check(
        [workspace["id"] for workspace in listed] == [jane["id"]],
        f"the account lists Jane's workspace alone ({[workspace['name'] for workspace in listed]})",
    )
    creating = await refused(act(agent, "account/workspaces#create", {"name": "Applicant: Mallory"}))
    check(beyond(creating), f"the account refuses it: no new workspace ({creating})")
    minting = await refused(act(agent, "account/keys#mint", {"workspace": jane["id"], "name": "escalated"}))
    check(beyond(minting), f"it mints no keys ({minting})")

    say("4b. The backend invites its ops person, another person, as Jane's reviewer")
    invitation = await act(ws, "workspace/invitations#invite", {"role": "editor", "invitee_name": REVIEWER_EMAIL})
    say("   invited", f"{invitation['role']} via {invitation['link'][:60]}… sent={invitation.get('sent')}")
    check(invitation["link"].startswith("http"), "the invitation is a link to hand over")
    check(invitation.get("email") == REVIEWER_EMAIL and invitation.get("sent") is False, "it names their address and says no mail went")
    say("   for review", f"the form: {form_link}")
    accepted = await reviewer_accepts(invitation["link"])
    say("   accepted", str(accepted.get("joined")))
    check((accepted.get("joined") or {}).get("role") == "editor", "the link lands them in Jane's workspace as an editor")
    reviewer_person = accepted.get("person")
    members = [member for member in (await ws.resource("tilo.workspace/members").load()).fields["people"] if not member["removed"]]
    say("   members", ", ".join(f"{member.get('name') or member['actor']['member'].get('person', '')[:8]} ({member.get('role')})" for member in members))
    check(
        reviewer_person is None or any(member["actor"]["member"].get("person") == reviewer_person and member.get("role") == "editor" for member in members),
        "the backend sees the reviewer among Jane's workspace's members",
    )
    check(
        all(member.get("name") != "Jane Doe's agent" for member in members),
        "no key of the account's names a person in the members list",
    )
    reviewer = Tilo(key=accepted["key"], url=url)

    say("4c. The reviewer, with their own key, finds Jane's workspace by name and reads the filled form and who filled it")
    listed = await workspaces_of(reviewer)
    found = next((workspace for workspace in listed if workspace["name"] == jane["name"]), None)
    check(found is not None and found["id"] == jane["id"], f"the reviewer's account lists {jane['name']!r}: {found}")
    check(found is not None and found.get("role") == "editor", f"with the role they have there ({found and found.get('role')})")
    rws = reviewer.workspace(jane["name"])
    seen = Document(rws, FORM)
    await seen.load()
    say("   read", f"{seen.kind}: {sorted(seen.fields)}")
    reviewed = values(seen)
    expected = filled_expected()
    check(
        all(reviewed.get(name) == value for name, value in expected.items()),
        f"the reviewer sees the filled values: {reviewed}",
    )
    history = await act(rws, f"{FORM}#history", {"last": 50})
    versions = [version for version in (history or {}).get("versions", []) if isinstance(version, Mapping)]
    for version in versions:
        say(
            "   history",
            str({
                key: version.get(key)
                for key in ("sentence", "by", "title", "group", "actor", "undone")
                if key in version
            }),
        )
    by_agent = [version for version in versions if acting_agent(version)]
    check(by_agent, f"{len(by_agent)} of {len(versions)} changes are the agent's")
    names = {(version.get("actor") or {}).get("name") for version in by_agent}
    check(names == {"Jane Doe's agent"}, f"History names the agent by its key's name ({names})")
    colours = {(version.get("actor") or {}).get("colour") for version in by_agent}
    check(len(colours) == 1 and None not in colours, f"in one colour ({colours})")
    people = {frozenset(acted_for(version.get("actor") or {})) for version in by_agent}
    acted_for_people = set().union(*people) if people else set()
    check(len(people) == 1 and acted_for_people, f"each on behalf of the one person ({people})")
    groups = {
        version["group"]: version.get("title")
        for version in by_agent
        if version.get("group")
    }
    say("   groups", str(groups))
    check(
        list(groups.values()) == [INVOCATION_TITLE],
        f"History names the agent's one group {INVOCATION_TITLE!r}",
    )
    check(reviewer_person is None or all(reviewer_person not in tree for tree in people),
          "the reviewer is not the person the agent acted for")

    say("4d. The reviewer undoes the agent's invocation")
    group_id = next(iter(groups))
    await act(rws, f"{FORM}#undo", {"invocation": group_id})
    await seen.refresh()
    back = values(seen)
    say("   after undo", str(back))
    check(not back.get("surname", {}).get("value"), "the surname is empty again")
    check(back.get("purpose", {"value": "Tourism"}).get("value") == "Tourism", "the purpose is back to what the form said")

    say("4e. No VM ran for any of it")
    usage = (await backend.read_account_resource(path="account/usage"))["fields"]
    subscription = usage.get("subscription") or {}
    rows = (subscription.get("usage") or {}).get("workspaces") or []
    jane_usage = next((row for row in rows if row.get("workspace") == jane["id"]), None)
    say("   usage", f"host {usage.get('host')!r}, plan {subscription.get('plan')!r}, {len(rows)} workspaces; Jane's: {jane_usage}")
    check(jane_usage is not None, "the account meters Jane's workspace")
    check((jane_usage or {}).get("vm_seconds", 0) == 0 and not (jane_usage or {}).get("running"), "no VM time in Jane's workspace, none running")
    check(
        sum(row.get("vm_seconds", 0) for row in rows) == 0 and not any(row.get("running") for row in rows),
        f"0 VM seconds across all {len(rows)} workspaces",
    )
    check(subscription.get("account") in acted_for_people, "the account is the person the agent acted for")

    say("4f. Revoking ends what it reached")
    await act(backend, f"account/keys/{minted['grant']}#revoke")
    gone = await refused(aws.list_resources())
    check(gone.startswith("key_revoked"), f"the agent's open session ends with its key ({gone})")
    if REVOKE_SERVER_KEY:
        second = await act(ws, "account/keys#mint", {"workspace": jane["id"], "name": "Jane Doe's second agent"})
        sws = Tilo(key=second["token"], url=url).workspace(jane["id"])
        await sws.list_resources()
        keys = (await backend.list_account_resources(path="account/keys"))["rows"]
        own = keys[0]
        await act(backend, f"account/keys/{own.get('id') or own.get('key')}#revoke")
        check((await refused(workspaces_of(backend))).startswith("key_revoked"), "the server key is refused")
        check((await refused(sws.list_resources())).startswith("key_revoked"), "the session of a key it minted ended with it")
        fresh = Tilo(key=second["token"], url=url).workspace(jane["id"])
        check((await refused(fresh.list_resources())).startswith("key_revoked"), "the key it minted is refused")

    for client in (agent, reviewer, backend):
        try:
            await client.aclose()
        except Refused:
            pass
    say("All of it worked")
    return 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
