"""What the app walk reads and how it names a control: no session and no app is started.

The walk drives two versions of one app from one step file, so the file itself is
what can drift: an op the driver stopped having, a selector that names neither
version, a read-back that no longer finds the notes an app lists. Each is held
here, on the walk's own helpers and on every step file in `app-walks/`.
"""
import copy
import datetime
import importlib.util
import json
import re
import sys
import threading
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("app_walk", HERE / "app-walk.py")
walk = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(walk)

#: The ops whose value the driver reads as text: a query it lowercases (`op_actions`), or the
#: text it types (`op_type`). Anything else there — a flag, a control to type into — is no text,
#: and stops the driver or types nothing.
TEXT_OPS = ("actions", "search", "type")

#: The actions every resource offers, which no app declares: the host's own verbs, offered
#: besides the app's and named as the host names them (a system verb keeps its id's own form).
HOST_ACTIONS = frozenset({
    "$create", "$scenario", "$opened", "$closed", "$send", "$wait", "$settle",
    "read", "open", "edit-text", "edit-flag", "edit-block", "insert-block",
    "delete-block", "share-link", "open-link", "outline", "activate",
})


def steps():
    """Every step file in `app-walks/`: the walks themselves, not the records
    of where a capability or a step went, which `compare` reads as data."""
    for path in sorted((HERE / "app-walks").glob("*.json")):
        if path in (walk.MOVED, walk.STEPS_MOVED):
            continue
        yield path, json.loads(path.read_text())


def ops_of(step):
    """Each op of a step, in either form: one list for both versions, or one
    list per version where the same errand is reached differently. Yields the
    version (None for a shared op), the op's name and its value."""
    ops = step.get("ops") or []
    if isinstance(ops, dict):
        for variant, listed in ops.items():
            for name, value in from_key(listed):
                yield variant, name, value
    else:
        for name, value in from_key(ops):
            yield None, name, value


def named_variants(spec):
    """The versions a step file drives: both while the Rust app still exists,
    only `tl` after the change that retires it leaves its entry out."""
    return [variant for variant in walk.VARIANTS if variant in spec]


def from_key(ops):
    for op in ops:
        _device, op = walk.split_on(op, None)
        (name, value), = op.items()
        yield name, value


class TheStepFiles(unittest.TestCase):
    def test_each_use_of_the_apps_own_actions_names_one_it_declares(self):
        """A step that runs one of its app's own actions names the id the app publishes: a
        tilolang app keeps the name its declaration has (`add_subscription`), so a step
        written with another spelling waits out its patience for a row no catalogue lists."""
        for path, spec in steps():
            tl = spec.get("tl") or {}
            package, app = tl.get("package"), tl.get("id")
            if not package or not app:
                continue
            source = HERE.parents[1] / "apps" / "tl" / package / "app.tl"
            if not source.is_file():
                continue
            text = source.read_text()
            actions = set(re.findall(
                r"(?:^|\n)\s*(?:primary\s+|destructive\s+|opened\s+|closed\s+)?"
                r"action\s+([a-z0-9_]+)\s*\(", text))
            types = set(re.findall(r"(?:^|\n)\s*type\s+([A-Za-z0-9_]+)", text))
            for step in spec.get("steps") or []:
                for variant, name, value in ops_of(step):
                    if name != "use":
                        continue
                    if isinstance(value, dict) and set(value) & set(walk.VARIANTS):
                        if variant not in value:
                            continue
                        value = value[variant]
                    if value.get("app") not in (None, app):
                        continue
                    kind = value.get("kind") or ""
                    if kind.startswith("tl."):
                        if not kind.startswith(f"tl.{app}."):
                            continue
                    elif "." in kind or kind not in types:
                        # A resource-addressed action, or a kind of another app's.
                        continue
                    action = value.get("action")
                    if action and action not in actions and action not in HOST_ACTIONS:
                        self.fail(f"{path.stem}: {kind}#{action} is no action {package} declares")

    def test_every_walk_names_the_versions_it_drives_and_their_apps(self):
        for path, spec in steps():
            with self.subTest(walk=path.stem):
                named = named_variants(spec)
                self.assertTrue(named, f"{path.stem} names no version")
                self.assertEqual(spec["app"], path.stem)
                for variant in named:
                    v = spec[variant]
                    # An app's version names the app it opens; a shell's names
                    # how its session starts, or nothing for the default one.
                    if "id" in v:
                        self.assertTrue(v["id"].startswith("so.tilo."))
                    else:
                        self.assertLessEqual(set(v), {"source", "session_args"})

    def test_every_walk_is_a_check_t_runs(self):
        """A walk t does not run guards nothing: each walk is run by exactly one check — a walk
        in no family under its own name in the `app-walk/{app}` matrix (or a check of its own), a member of a family
        under that family's check, and the apps family split into one check per walk in
        `app-walk/apps/{walk}` — each baseline belongs to a walk, and the walks of one family
        start their sessions the same way, so one session per version can walk them all."""
        import re
        toml = (HERE.parents[1] / "t.toml").read_text()
        block = toml[toml.index('name = "app-walk/{app}"'):]
        listed = set(re.findall(r'"([a-z0-9-]+)"',
                                re.search(r"^app = \[(.*?)\]", block, re.M).group(1)))
        # A walk that needs a check no other walk does (a package that carries Rust, built by its
        # own check) is a check of its own.
        listed |= {name for name in re.findall(r'^name = "app-walk/([a-z0-9-]+)"$', toml, re.M)
                   if (HERE / "app-walks" / f"{name}.json").is_file()}
        split = toml[toml.index('name = "app-walk/apps/{walk}"'):]
        walked = set(re.findall(r'"([a-z0-9-]+)"',
                                re.search(r"^walk = \[(.*?)\]", split, re.M).group(1)))
        self.assertEqual(listed, set(walk.checks()) - {"apps"})
        self.assertEqual(walked, {path.stem for path, _spec in walk.family_of("apps")})
        files = {path.stem for path, _spec in steps()}
        for path, spec in steps():
            with self.subTest(walk=path.stem):
                family = spec.get("family")
                if family is None:
                    self.assertIn(path.stem, listed)
                elif family == "apps":
                    self.assertIn(path.stem, walked)
                else:
                    self.assertIn(family, listed)
        for baseline in (HERE / "app-walks" / "baseline").glob("*.json"):
            self.assertIn(baseline.stem, files)
        for family in walk.checks():
            members = walk.family_of(family)
            for variant in walk.VARIANTS:
                starts = {json.dumps([walk.session_args_of(spec, variant, d["name"])
                                      for d in walk.devices_of(spec)])
                          for _p, spec in members if variant in spec}
                with self.subTest(family=family, variant=variant):
                    self.assertLessEqual(len(starts), 1)

    def test_every_device_a_step_names_is_one_the_walk_has(self):
        """An op on a device the walk never paired would fail on the run, after minutes of
        start: the step file is held to its own `devices` here."""
        for path, spec in steps():
            names = {d["name"] for d in walk.devices_of(spec)}
            for step in spec["steps"]:
                ops = step.get("ops") or []
                listed = [op for each in ops.values() for op in each] \
                    if isinstance(ops, dict) else ops
                said = [step.get("on")] + [op.get("on") for op in listed]
                for device in filter(None, said):
                    with self.subTest(walk=path.stem, step=step["id"], device=device):
                        self.assertIn(device, names - {""})

    def test_every_op_is_one_the_driver_has(self):
        driver = [name[len("op_"):] for name in dir(walk.Walk) if name.startswith("op_")]
        for path, spec in steps():
            for step in spec["steps"]:
                for variant, name, _value in ops_of(step):
                    with self.subTest(walk=path.stem, step=step["id"], variant=variant, op=name):
                        self.assertIn(name, driver)

    def test_every_op_that_reads_text_is_asked_text(self):
        """An op whose value the driver reads as text is handed text: a query (`query.lower()`)
        or what is typed. A flag or a control to type into there does not fail as that step —
        it stops the driver mid-walk, taking the whole family's run with it, or types nothing
        and fails steps later with the wrong reason. The form an op declares is held here, in
        seconds, beside the one that holds an op's name."""
        for path, spec in steps():
            for step in spec["steps"]:
                for _variant, name, value in ops_of(step):
                    if name not in TEXT_OPS:
                        continue
                    for asked in self.asked(value):
                        with self.subTest(walk=path.stem, step=step["id"], op=name):
                            self.assertIsInstance(asked, str, f"{name} in {step['id']} takes text")
                            self.assertTrue(asked.strip())

    def asked(self, value):
        """Each value `value` means: the value itself, or one per version for an op that names
        them that way (`{"search": {"tl": "GitHub"}}`)."""
        if isinstance(value, dict) and set(value) & set(walk.VARIANTS):
            return [value[name] for name in walk.VARIANTS if name in value]
        return [value]

    def test_every_step_says_what_a_person_is_doing(self):
        for path, spec in steps():
            for step in spec["steps"]:
                with self.subTest(walk=path.stem, step=step["id"]):
                    self.assertTrue(step["said"].strip())
                    self.assertTrue(step["id"].strip())

    def test_a_value_that_differs_between_versions_names_each_of_them(self):
        """A selector written for one version alone would press nothing in the
        other, and the walk would report a missing control where there is one.
        A step with several controls to try names each of them for the versions
        it is written for, and one for every version the walk drives."""
        for path, spec in steps():
            named = named_variants(spec)
            for step in spec["steps"]:
                for variant, name, value in ops_of(step):
                    if name in ("press_any", "offered"):
                        for each in named if variant is None else [variant]:
                            found = [alternative for alternative in value
                                     if walk.alternative(alternative, each) is not None]
                            with self.subTest(walk=path.stem, step=step["id"], op=name,
                                              variant=each):
                                self.assertTrue(found, f"{name} in {step['id']} offers "
                                                       f"nothing in the {each} version")
                    else:
                        self.assert_named_both(path, step, name, value, named)

    def assert_named_both(self, path, step, op, value, named):
        if isinstance(value, dict) and set(value) & set(walk.VARIANTS):
            with self.subTest(walk=path.stem, step=step["id"], op=op):
                self.assertLessEqual(set(named), set(value),
                                     f"{op} in {step['id']} names only some versions")
        elif isinstance(value, list):
            for inner in value:
                self.assert_named_both(path, step, op, inner, named)
        elif isinstance(value, dict):
            for key, inner in value.items():
                if key in ("control", "selectors"):
                    self.assert_named_both(path, step, op, inner, named)


class TheStepsARunNames(unittest.TestCase):
    """`t test app-walk/apps/files --test video` walks the walk's setup and only the steps the
    run names, in the walk's order, each with its whole patience: a step run on its own is not
    held to the five seconds a failed step before it would cut, so it can be compared between
    main and a branch. A name no step has fails before a session starts, naming the steps there
    are."""

    SPEC = {"steps": [{"id": "open", "said": "open"}, {"id": "video", "said": "video"},
                      {"id": "book", "said": "book"}]}

    def test_a_run_walks_only_the_steps_it_names_in_the_walks_order(self):
        self.assertEqual([step["id"] for _index, step in
                          walk.steps_in_walk(self.SPEC, ["book", "open"])], ["open", "book"])

    def test_a_run_that_names_no_step_walks_every_step(self):
        self.assertEqual([step["id"] for _index, step in walk.steps_in_walk(self.SPEC)],
                         ["open", "video", "book"])

    def test_a_named_step_keeps_the_number_it_has_in_the_whole_walk(self):
        self.assertEqual([index for index, _step in walk.steps_in_walk(self.SPEC, ["book"])], [3])

    def test_a_name_no_step_has_fails_before_a_session_and_names_the_steps(self):
        with self.assertRaises(walk.Failed) as failed:
            walk.check_step_names([(HERE, self.SPEC)], ["vidio"])
        said = str(failed.exception)
        self.assertIn("'vidio'", said)
        self.assertIn("book, open, video", said)

    def test_shared_setup_is_walked_once_in_order_even_when_named_too(self):
        spec = {"steps": [{"id": "open"}, {"id": "unrelated"},
                          {"id": "write", "requires": ["open"]},
                          {"id": "read", "requires": ["write"]},
                          {"id": "edit", "requires": ["write"]}]}
        plan = walk.steps_in_walk(spec, ["edit", "read", "open", "read"])
        self.assertEqual([(i, s["id"]) for i, s in plan],
                         [(1, "open"), (3, "write"), (4, "read"), (5, "edit")])
        self.assertEqual([s for _, s in walk.steps_in_walk(spec)], spec["steps"])

    def test_setup_must_name_earlier_steps_in_the_same_walk(self):
        for requires in (None, "open", [None], ["missing"], ["read"], ["later"]):
            spec = {"steps": [{"id": "open"}, {"id": "read", "requires": requires},
                              {"id": "later", "requires": ["read"]}]}
            with self.subTest(requires=requires), self.assertRaisesRegex(walk.Failed, "read"):
                walk.steps_in_walk(spec, ["read"])

    def test_filtered_notes_tag_and_import_start_with_the_named_note(self):
        _, spec = walk.load_walk("notes")
        for names, targets in [
            (["tag"], ["tag"]),
            (["import"], ["import"]),
            (["tag-list"], ["tag", "tag-list"]),
            (["import", "tag", "write", "tag"], ["tag", "import"]),
            (["import", "agent-edits-a-paragraph", "tag-list"],
             ["agent-edits-a-paragraph", "tag", "tag-list", "import"]),
        ]:
            with self.subTest(names=names):
                plan = walk.steps_in_walk(spec, names)
                self.assertEqual([step["id"] for _, step in plan], ["open", "write", *targets])
                self.assertIn({"launch": True}, plan[0][1]["ops"])
                self.assertIn({"type": "Trip to Lisbon"}, plan[1][1]["ops"]["tl"])
        self.assertEqual(walk.steps_in_walk(spec), list(enumerate(spec["steps"], start=1)))

    def test_filtered_notes_cannot_run_without_the_title_step(self):
        _, spec = walk.load_walk("notes")
        for name in ("tag", "import"):
            steps = [s for s in spec["steps"] if s["id"] in ("open", name)]
            with self.subTest(name=name), self.assertRaisesRegex(walk.Failed, "write"):
                walk.steps_in_walk({"steps": steps}, [name])

    def test_filtered_reader_opens_the_walks_book_and_turns_the_page(self):
        _, spec = walk.load_walk("ebook")
        plan = walk.steps_in_walk(spec, ["reader-collections"])
        self.assertEqual([step["id"] for _, step in plan],
                         ["open", "open-a-book", "read-on", "reader-collections"])
        launch, book, turn, collections = [step["ops"] for _, step in plan]
        self.assertIn({"launch": True}, launch)
        epub = next(op["epub"] for op in book if "epub" in op)
        self.assertEqual(epub["name"], "The Tide Glass.epub")
        self.assertEqual([c["title"] for c in epub["chapters"]], ["The Tide", "The Glass"])
        self.assertIn({"choose": {"name": epub["name"]}}, book)
        self.assertIn({"wait_for": "Chapter 1 of 2 (0%)"}, book)
        self.assertIn({"press_any": ["Next"]}, turn)
        self.assertEqual(collections[0], {"wait_for": "Chapter 2 of 2 (52%)"})
        self.assertEqual(collections[-1], collections[0])

    def test_the_named_step_keeps_its_whole_patience(self):
        class Shots:
            def mkdir(self, **_):
                pass

        walked = walk.Walk.__new__(walk.Walk)
        walked.spec = self.SPEC
        walked.variant = "tl"
        walked.shots = Shots()
        walked.shared = True
        walked.v = {}
        walked.steps = []
        walked.discover = False
        walked.session = None
        walked.mail = None
        walked.speed = None
        walked.devices = None
        walked.switch_shell_theme = lambda dark: None
        walked.opens = lambda: {}
        walked.stop_services = lambda: None
        waited = []

        def step(index, step):
            waited.append((index, step["id"], walk.patience(30.0)))
            walked.steps.append({"id": step["id"]})

        walked.step = step
        walk.Walk.walk(walked, only=["video"])
        self.assertEqual(waited, [(2, "video", 30.0)])


class ThePackagesAWalkInstalls(unittest.TestCase):
    """Every tilolang package a walk installs is in the tree, and the walk looks for the file
    `tilolang build` names it after: its app id's last part, not its directory. A walk that
    names `*` installs every tilolang app (`packages_of` says which), so that is what is held
    here, the marker itself never being a package."""

    def test_every_package_a_walk_names_is_built_under_its_app_id(self):
        every_tl_app = {name for name, _ident in walk.tl_apps()}
        for path, spec in steps():
            for variant in named_variants(spec):
                packages = walk.packages_of(spec, variant)
                named = (spec.get("packages") or []) + (spec[variant].get("packages") or [])
                if walk.EVERY_TL_APP in named:
                    with self.subTest(walk=path.stem, variant=variant):
                        self.assertEqual(set(packages), every_tl_app,
                                         f"{walk.EVERY_TL_APP} installs every tilolang app")
                for package in packages:
                    with self.subTest(walk=path.stem, variant=variant, package=package):
                        self.assertTrue(
                            (walk.package_dir(package) / "app.tl").is_file())
                        self.assertTrue(walk.tapp_name(package))
        self.assertEqual(walk.tapp_name("files"), "file-explorer")


class TheFramesTheDriverSends(unittest.TestCase):
    """The driver speaks the action model's frame version, which the session refuses any other
    of: when the Rust side moved to 5 and the driver kept 4, every walk's first launch was
    refused and no walk opened an app."""

    def test_the_driver_sends_the_version_the_action_model_reads(self):
        import re
        import real_apps
        remote = (HERE.parents[1] / "crates/core/actions/src/remote.rs").read_text()
        version = re.search(r"pub const REMOTE_ACTIONS_VERSION: u16 = (\d+);", remote)
        self.assertIsNotNone(version, "remote.rs names REMOTE_ACTIONS_VERSION")
        self.assertEqual(real_apps.FRAME_VERSION, int(version.group(1)))


class ThePlacementAWalkDerives(unittest.TestCase):
    """A screen is placed beside another device's from the layout the session publishes: the
    right edge of that device's screens, never a constant that a changed screen count would leave
    in empty canvas."""

    def test_a_screen_stands_at_another_devices_right_edge(self):
        displays = [
            {"device": "laptop", "rect": [0, 0, 1920, 1080], "local": False},
            {"device": "laptop", "rect": [1920, 0, 1280, 720], "local": False},
            {"device": "phone", "rect": [0, 0, 1280, 800], "local": True},
        ]
        self.assertEqual(walk.place_beside(displays, "laptop"), (3200, 0))
        self.assertIsNone(walk.place_beside(displays, "tablet"),
                          "a device with no screen placed here has no edge")

    def test_the_walk_places_the_phone_beside_the_laptop(self):
        steps = walk.load_walk("displays-across-devices")[1]["steps"]
        placing = next(step for step in steps if step["id"] == "phone-places-itself")
        self.assertTrue(
            any("place_beside" in op for op in placing["ops"]),
            "the phone's screen is placed at the laptop's own edge",
        )
        self.assertFalse(
            any("use" in op and op["use"].get("action") == "place-display"
                for op in placing["ops"]),
            "no constant x places the phone away from the laptop's edge",
        )


class SetupTransitions(unittest.TestCase):
    def test_an_outgoing_setup_page_is_pressed_only_once(self):
        pages = ["Later", "Not now", "Continue to desktop"]
        pressed = []

        class Session:
            def targets(self, names=(), **kwargs):
                # The transition still exposes the outgoing page alongside the next one.
                return [{"name": name, "rect": [0, index * 100, 10, 10]}
                        for index, name in enumerate(pages)
                        if len(pressed) - 1 <= index <= len(pressed) and name in names]

            def click_at(self, x, y):
                name = pages[int(y // 100)]
                if name in pressed:
                    raise AssertionError(f"pressed {name} twice")
                pressed.append(name)

        walk.through_setup(Session())
        self.assertEqual(pressed, pages)


class TheSessionAWalkStartsIn(unittest.TestCase):
    """Every walk's own session starts from the environment app-walk.py gives it, a walk of
    one device included: that one has no device environment, and its start crashed on it."""

    def test_every_walk_starts_its_own_session_beside_its_local_services(self):
        state = Path("/walk-state")
        for path, spec in steps():
            with self.subTest(walk=path.stem):
                env = walk.first_device_env(state, spec)
                self.assertTrue(all(isinstance(k, str) and isinstance(v, str)
                                    for k, v in env.items()), env)
                self.assertEqual(env["TILO_PROJECTOR_RUNTIME_DIR"], str(state / "projector"))
                self.assertEqual(walk.LAN_NETWORKS_ENV in env,
                                 len(walk.devices_of(spec)) > 1, env)

    def test_a_walk_of_one_device_and_one_of_two_both_start(self):
        state = Path("/walk-state")
        one = walk.first_device_env(state, {"app": "one"})
        self.assertNotIn(walk.LAN_NETWORKS_ENV, one)
        two = walk.first_device_env(state, {"app": "two", "devices": ["laptop", "phone"]})
        self.assertEqual(two[walk.LAN_NETWORKS_ENV], "127.0.0.1")


class ASessionThatStoppedAnswering(unittest.TestCase):
    """A control call the session never answers fails naming where the session's main loop
    waits, as its liveness socket answers a heartbeat on its own threads."""

    def test_the_failure_names_the_main_threads_wait(self):
        import socket
        import tempfile
        import threading

        with tempfile.TemporaryDirectory() as root:
            control = Path(root) / "control.sock"
            silent = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            silent.bind(str(control))
            silent.listen(1)
            live = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            live.bind(f"{control}.live")
            live.listen(1)
            stalled = {"stalled": {"budget_ms": 2000, "ticks": 7, "main_thread_cpu_ms": 0,
                                   "threads": [{"tid": 1, "name": "tilo-session", "state": "S",
                                                "wait": "futex_wait_queue",
                                                "backtrace": "std::sync::mpmc::recv\n"
                                                             "tilo_session::run::frame"}]}}

            def answer():
                conn, _ = live.accept()
                with conn:
                    conn.recv(1 << 16)
                    conn.sendall(json.dumps(stalled).encode() + b"\n")

            threading.Thread(target=answer, daemon=True).start()
            with self.assertRaises(walk.Failed) as failed:
                walk.real_apps.control_call(control, {"op": "windows"}, timeout=0.2)
            silent.close()
            live.close()
        said = str(failed.exception)
        self.assertIn("did not answer windows", said)
        self.assertIn("state=S wait=futex_wait_queue", said)
        self.assertIn("std::sync::mpmc::recv | tilo_session::run::frame", said)


class TheSessionAWalkAttachesTo(unittest.TestCase):
    """A walk's steps walked in a session already running (`--session`, `cargo headless`'s
    state) act on that session's control socket and app store, and a stopped one is refused."""

    def test_the_ready_file_in_the_state_names_the_session_and_its_store(self):
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp)
            control = state / "control.sock"
            control.touch()
            (state / "ready.json").write_text(json.dumps({
                "control": str(control), "runtime": str(state / "run"), "state": str(state),
                "bin": "/b", "store": str(state / "store"), "pid": 1}))
            session = walk.attached_session(state)
            self.assertEqual(session.control_socket(), str(control))
            self.assertEqual(session.state, state.resolve())
            self.assertEqual(session.store, state / "store")
            control.unlink()
            with self.assertRaisesRegex(walk.Failed, "has stopped"):
                walk.attached_session(state / "ready.json")
            with self.assertRaisesRegex(walk.Failed, "no running session"):
                walk.attached_session(state / "elsewhere")


class TheAsksAWalkReads(unittest.TestCase):
    """A program's question is a `tilo.invocations` record, and a reading of it answers
    `records`, each with its record's `value`, whose `items` are the calls. A walk that read
    the calls a level too high saw no question at all, so every file chooser's answer timed
    out with nothing asked."""

    def test_the_invocations_reading_holds_its_calls_under_its_records_value_items(self):
        reading = {
            "records": [{"value": {
                "items": [
                    {"id": "a", "status": "waiting", "asked": {"files": {}}},
                    {"id": "b", "status": "ended"},
                ],
                "total": 2,
                "waiting": 1,
            }}],
            "revision": "1",
        }
        self.assertEqual([row["id"] for row in walk.asked_rows(reading)], ["a", "b"])

    def test_a_reading_of_another_shape_holds_none(self):
        self.assertEqual(walk.asked_rows(None), [])
        self.assertEqual(walk.asked_rows({"records": []}), [])
        # The calls a level too high, as a walk that missed the reading's records read them.
        self.assertEqual(walk.asked_rows({"items": [{"id": "a"}]}), [])

    def test_the_answer_a_walk_gives_is_the_only_question_a_yes_answers(self):
        chooser = {"id": "f", "asked": {"files": {}}}
        # The wire writes every asked record with `files`, null where the person
        # picks none: a yes it answers is the one whose files hold no choice.
        sending = {"id": "s", "asked": {"words": "Send the request?", "files": None}}
        self.assertIsNotNone(walk.answerable_ask([sending]))
        self.assertEqual(walk.answerable_ask([chooser, sending]), sending)
        self.assertIsNone(walk.answerable_ask([chooser]),
                          "a file chooser's answer names what was chosen")
        self.assertIsNone(walk.answerable_ask([]))
        self.assertIsNone(walk.answerable_ask(None))



class TheQuestionAWalkPressesIfAsked(unittest.TestCase):
    """`press_when_any` answers a question an app may ask, such as the first time it opens, and
    goes on when none is asked: a step that waits for it then fails on what it looks for next,
    not on a question the app no longer asks there."""

    class Screen:
        """A session whose control `shows` is drawn once `after` looks for it have passed."""

        def __init__(self, shows, after=0):
            self.shows, self.after, self.looked, self.clicked = shows, after, 0, []

        def control(self, _session, selector):
            self.looked += 1
            if selector == self.shows and self.looked > self.after:
                return {"name": selector, "rect": [10, 20, 30, 40]}
            return None

        def click_at(self, x, y):
            self.clicked.append((x, y))

    def press_when_any(self, screen, selectors, within):
        driver = type("Driver", (), {})()
        driver.session, driver.variant = screen, "tl"
        driver.identity = lambda _target: {}
        saved = walk.control, walk.drawn
        walk.control, walk.drawn = screen.control, lambda _target: True
        try:
            return walk.Walk.op_press_when_any(driver, {"selectors": selectors, "within": within})
        finally:
            walk.control, walk.drawn = saved

    def test_a_question_drawn_is_pressed(self):
        screen = self.Screen("Allow", after=3)
        answer = self.press_when_any(screen, ["Allow"], 5)
        self.assertEqual(answer["pressed"], "Allow")
        self.assertEqual(screen.clicked, [(25, 40)])

    def test_no_question_asked_is_no_failure(self):
        screen = self.Screen("Allow")
        began = time.monotonic()
        answer = self.press_when_any(screen, ["Keep"], 0.3)
        self.assertIsNone(answer["pressed"])
        self.assertEqual(screen.clicked, [])
        self.assertLess(time.monotonic() - began, 2, "it waits only its own time")


# state_dump serializes the layout, with IDs and no workspace names.
# windows separately renders the names. Two workspaces can show the same one.
WORKSPACE = "10000000-0000-4000-8000-000000000001"
OTHER_WORKSPACE = "10000000-0000-4000-8000-000000000002"


def wire_window(app, *, window=1, tab=5, group=9, active=True, title="Files"):
    return {"workspace": "Studio", "strip": 4, "group": group, "tab": tab, "window": window,
            "kind": "Foreign", "app_id": app, "title": title, "active": active, "floating": False,
            "rect": [32, 4, 1216, 784], "frames": 8, "resource": None, "item": None,
            "surface": {"mapped": True, "geometry": [0, 52, 1280, 662],
                        "window_geometry": [0, 0, 1280, 662], "outputs": ["HEADLESS-1"],
                        "buffer": {"attached": True, "size": [1280, 662], "scale": 1},
                        "commits": 8, "last_commit_ms": 555, "clip": None,
                        "effect": {"offset": [0.0, 0.0], "scale": 1.0, "opacity": 1.0},
                        "covered_by": [], "pictured": [], "stack": 0, "protected": False},
            "app_draws_dark": False}


def wire_state(*windows, workspace=WORKSPACE):
    groups = {}
    front, = [w for w in windows if w["active"]]
    for w in windows:
        group = groups.setdefault(w["group"], {"id": w["group"], "active_tab": w["tab"],
                                               "tabs": [], "width": "Normal", "maximized": False})
        if w["active"]:
            group["active_tab"] = w["tab"]
        group["tabs"].append({"id": w["tab"], "title": w["title"],
                              "tile": {"Foreign": {"app_id": w["app_id"], "surface_id": w["window"]}}})
    strip = {"id": front["strip"], "name": "", "window_groups": list(groups.values())}
    return {"workspace_tree": {"schema_version": 1, "active": workspace,
                               "active_strip": {workspace: strip["id"]},
                               "active_group": {str(strip["id"]): front["group"]},
                               "workspaces": [{"id": workspace, "strips": [strip]}]},
            "held_workspaces": [{"workspace": workspace}],
            "chrome": {"session_locked": False, "in_transition": False, "overlays": {}}}


def live_page(rows, app, *, peer="12", workspace=WORKSPACE, other=()):
    page = {"rows": rows, "revision": "1", "exhausted": True,
            "providers": [{"app_id": app, "workspace": workspace, "provider": peer, "live": True},
                          *other]}
    return walk.real_apps.frame({"CatalogueResponse": {"correlation": 1, "result": {"Ok": page}}})


def live_action(app, resource, action, params=(), peer="12"):
    return {"app_id": app, "provider": peer, "resource": {"id": resource},
            "action": {"address": {"resource": resource, "action": action},
                       "params": [{"name": p, "ty": "text", "required": True} for p in params]}}


class ShellStoryName(unittest.TestCase):
    """The actual story and session codec, with an in-memory wire and saved-name read."""

    @classmethod
    def setUpClass(cls):
        shell = HERE.parents[1] / "os/containers/tilo-lounge/stories/shell"
        with mock.patch.object(sys, "path", [str(shell), *sys.path]):
            import story
        cls.story = story

    def setUp(self):
        # Skip Person's setup of a desktop. No session or identity is created.
        self.one = self.story.Person.__new__(self.story.Person)
        self.one.key, self.one.name = "ada", "Ada"
        self.one.story = mock.Mock()
        self.one.session = walk.real_apps.Session(HERE)
        self.one.session.control = self.control
        self.one.state = mock.MagicMock()
        self.record = self.one.state.__truediv__.return_value
        self.record.is_file.return_value = True
        self.record.read_text.return_value = json.dumps({"display_name": "Ada"})
        self.address = {"resource": "session:people", "action": "set-name"}
        self.offer = {"app_id": "so.tilo.session", "provider": "session.services",
                      "action": {"address": self.address}}
        self.rows = [self.offer]
        self.calls = []
        self.reads = 0
        self.face = "Ada: open your card"
        self.shown = [20, 0, 40, 30]
        self.status = {"Completed": {"output": {}}}
        self.stale = False

    def control(self, request):
        if request.get("op") == "list_targets":
            self.reads += 1
            return {"targets": [{"name": self.face, "shown": self.shown, "pressable": True}]}
        message = request["message"]
        if "CatalogueRequest" in message:
            page = {"revision": "1", "exhausted": True, "rows": self.rows}
            return walk.real_apps.frame({"CatalogueResponse": {"correlation": 1, "result": {"Ok": page}}})
        call = message["Invoke"]
        self.calls.append(call)
        return walk.real_apps.frame({"Receipt": {
            "invocation": "earlier" if self.stale else call["invocation"], "status": self.status,
        }})

    def test_only_the_sessions_offered_rename_can_reach_either_face(self):
        other = dict(self.offer, app_id="other", provider="other")
        for label in ("Ada: open your card", "Ada: style and workspaces"):
            self.rows = [other, self.offer]
            self.face = label
            self.one.name_self("Ada")
            self.assertEqual(self.calls[-1]["target"], {"provider": "session.services",
                                                        "address": self.address})
            self.assertEqual(self.calls[-1]["argument"], {"Json": {"name": "Ada"}})
        self.assertEqual(len(self.calls), 2)
        self.assertEqual(self.record.read_text.call_count, 2)
        for rows in ([], [other], [self.offer, self.offer]):
            self.rows = rows
            with self.assertRaises(walk.Failed):
                self.one.name_self("Ada")
        self.assertEqual(len(self.calls), 2)

    def test_no_bar_poll_or_replay_for_an_unverified_rename_even_if_the_name_already_matches(self):
        failed = {"code": "refused", "message": "private marker", "retryable": False}
        for status, stale in (
            ({"Completed": {"output": {}}}, True), ("Accepted", False),
            ({"Failed": {"error": failed}}, False), ({"Rejected": {"error": "NotPermitted"}}, False),
            ({"Cancelled": {"message": "private marker"}}, False),
        ):
            with self.subTest(status=next(iter(status)) if isinstance(status, dict) else status):
                self.status, self.stale = status, stale
                self.calls.clear()
                with self.assertRaises(walk.Failed) as denied:
                    self.one.name_self("Ada")
                self.assertNotIn("private marker", str(denied.exception))
                self.assertEqual(len(self.calls), 1)
        self.assertEqual(self.reads, 0)
        self.record.read_text.assert_not_called()

    def test_a_completed_rename_still_needs_the_exact_face_and_the_kept_name(self):
        for label, shown in (("Dr Ada: open your card", self.shown), (self.face, None)):
            with mock.patch.object(self, "face", label), mock.patch.object(self, "shown", shown), \
                    mock.patch.object(walk.real_apps, "time") as clock:
                clock.monotonic.return_value = 0
                clock.sleep.side_effect = lambda _: setattr(clock.monotonic, "return_value", 15)
                with self.assertRaisesRegex(walk.Failed, "bar naming"):
                    self.one.name_self("Ada")
        self.record.read_text.assert_not_called()
        self.record.read_text.return_value = json.dumps({"display_name": "Adele"})
        with self.assertRaisesRegex(walk.Failed, "identity"):
            self.one.name_self("Ada")
        self.record.read_text.return_value = json.dumps({"display_name": "Ada"})
        self.one.name_self("Ada")
        self.assertEqual(len(self.calls), 4)


class BrowserStory(unittest.TestCase):
    """The Nextcloud stories use the real session codec with an offline transport."""

    @classmethod
    def setUpClass(cls):
        shell = HERE.parents[1] / "os/containers/tilo-lounge/stories/shell"
        with mock.patch.object(sys, "path", [str(shell), *sys.path]):
            import nextcloud
        cls.story = nextcloud

    def setUp(self):
        # Serialized by the_story_reads_the_published_browser_page in tilolang-tilo.
        fixture = HERE.parents[1] / "crates/lang/tilolang-tilo/tests/fixtures/browser-page.json"
        self.frame = json.loads(fixture.read_text())
        self.page = self.frame["message"]["CatalogueResponse"]["result"]["Ok"]
        self.row, = self.page["rows"]
        self.window = wire_window("so.tilo.browser", title="Story page")
        self.window["resource"] = self.row["resource"]["id"]
        self.state = wire_state(self.window)
        self.state["peers"] = {"own": {"publisher": "local", "agent": False, "user": "reader"}}
        self.windows = [self.window]
        self.value = {"ok": True, "outline": "First section", "title": "Grant access"}
        self.calls = []
        self.session = walk.real_apps.Session(HERE)
        self.session.control = self.control
        self.one = SimpleNamespace(session=self.session)

    def control(self, request):
        if request.get("op") == "windows":
            self.assertEqual(request["app_id"], "so.tilo.browser")
            return {"answer": {"windows": self.windows}}
        if request.get("op") == "state_dump":
            return {"state": self.state}
        message = request["message"]
        if "CatalogueRequest" in message:
            self.assertEqual(message["CatalogueRequest"]["query"]["app_id"], "so.tilo.browser")
            return copy.deepcopy(self.frame)
        self.calls.append(message["Invoke"])
        return walk.real_apps.frame({"Receipt": {
            "invocation": self.calls[-1]["invocation"],
            "status": {"Completed": {"output": {"value": self.value}}},
        }})

    def test_browser_story_finds_the_published_page_read(self):
        self.assertEqual(self.story.page_action(self.one, "read-page"), self.row)
        self.assertEqual(self.calls, [])
        self.assertEqual(self.story.page_says(self.one), "First section")
        call, = self.calls
        self.assertEqual(call["target"], {"provider": "12", "address": {
            "resource": "tl:so.tilo.browser:story-page", "action": "read_page"}})
        self.assertEqual(call["argument"], {"Json": {}})
        self.assertNotIn("confirmation", call)

    def wait_for_page(self, *wakeups, at_deadline=None):
        """Use the ordinary wait loop and advance its clock only when it sleeps."""
        times = iter((*wakeups, 60))
        with mock.patch.object(walk.real_apps, "time") as clock:
            clock.monotonic.return_value = 0

            def wake(seconds):
                self.assertEqual(seconds, 1.0)
                clock.monotonic.return_value = next(times)
                if clock.monotonic.return_value == 60 and at_deadline:
                    at_deadline()

            clock.sleep.side_effect = wake
            return self.story.wait_for_sign_in_page(self.one)

    def test_page_timeout_does_not_read_a_later_page_to_explain_the_last_poll(self):
        schedule = {"ok": True, "outline": "Orchard workshop timetable", "title": "Grant access"}
        refusal = {"ok": False, "outline": "Grant access", "message": "Orchard invitation"}
        for last, later, reason in (
            (schedule, refusal, "no recognized sign-in step"),
            (refusal, schedule, "unsuccessful Browser reply"),
        ):
            with self.subTest(reason=reason):
                self.calls.clear()
                self.value = last
                with self.assertRaises(walk.Failed) as failure:
                    self.wait_for_page(at_deadline=lambda: setattr(self, "value", later))
                self.assertEqual(str(failure.exception),
                                 f"Could not verify the Nextcloud sign-in page ({reason})")
                self.assertIs(self.value, later)
                self.assertEqual([c["target"]["address"]["action"] for c in self.calls], ["read_page"])

    def test_page_timeout_keeps_the_last_failed_check_when_the_window_closes(self):
        def closed(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}):
                self.windows.clear()
            return reply

        self.session.control = closed
        self.value = {"ok": False, "message": "Orchard workshop is private"}
        with self.assertRaises(walk.Failed) as failure:
            self.wait_for_page(1)
        self.assertEqual(str(failure.exception), "Could not verify the Nextcloud sign-in page "
                                                "(missing Browser window)")
        self.assertEqual(len(self.calls), 1)

    def test_page_wait_distinguishes_an_unavailable_reader_offer_and_outline(self):
        for obj, change, reason, reads in (
            (self.state, {"peers": None}, "missing Browser reader", 0),
            (self.page, {"providers": []}, "unverified live Browser page action", 0),
            (self.page, {"rows": [self.row, self.row]}, "unverified live Browser page action", 0),
            (self.page, {"rows": []}, "no page read offered", 0),
            (self.value, {"outline": None}, "missing or invalid Browser page outline", 1),
            (self.value, {"outline": ""}, "empty Browser page outline", 1),
        ):
            with self.subTest(reason=reason), mock.patch.dict(obj, change):
                self.calls.clear()
                with self.assertRaises(walk.Failed) as failure:
                    self.wait_for_page()
                self.assertEqual(str(failure.exception),
                                 f"Could not verify the Nextcloud sign-in page ({reason})")
                self.assertEqual(len(self.calls), reads)

    def test_browser_poll_reports_only_the_failed_binding_stage(self):
        # The window carries a display label. Only the held tab can supply its workspace id.
        # Even a label that looks exactly like another held workspace id is not an id.
        self.window["workspace"] = OTHER_WORKSPACE
        self.window["title"] = "https://example.invalid/private"
        self.state["workspace_tree"]["workspaces"].append({"id": OTHER_WORKSPACE, "strips": []})
        self.state["held_workspaces"].append({"workspace": OTHER_WORKSPACE})
        self.value = {"ok": True, "outline": "Grant access"}
        surface = self.window["surface"]
        for obj, change, stage in (
            (self.window, {"app_id": "browser"}, "unverified Browser window identity"),
            (self.window, {"active": False}, "Browser window not focused"),
            (surface, {"mapped": False}, "Browser surface not visible"),
            (surface, {"covered_by": [[0, 0, 400, 300]]}, "Browser surface not visible"),
            (self.window, {"tab": 42}, "unverified Browser workspace binding"),
            (self.state, {"held_workspaces": []}, "unverified Browser workspace binding"),
            (self.state["peers"]["own"], {"user": None}, "missing Browser reader"),
        ):
            with self.subTest(stage=stage), mock.patch.dict(obj, change):
                with self.assertRaises(walk.Failed) as failure:
                    self.wait_for_page()
                self.assertEqual(str(failure.exception),
                                 f"Could not verify the Nextcloud sign-in page ({stage})")
        self.windows.append(dict(self.window, active=False, tab=6))
        with self.assertRaisesRegex(walk.Failed, "ambiguous Browser windows"):
            self.wait_for_page()
        self.windows.pop()
        self.assertEqual(self.calls, [])
        self.assertEqual(self.wait_for_page(), "Grant access")
        self.assertEqual(len(self.calls), 1)

    def test_browser_outline_is_independent_of_presentation_but_controls_are_not(self):
        self.value = {"ok": True, "outline": "Grant access"}
        for change in ({"buffer": None}, {"buffer": {"attached": False}},
                       {"clip": [0, 0, 400, 300]}):
            with self.subTest(change=change), mock.patch.dict(self.window["surface"], change):
                self.calls.clear()
                self.assertEqual(self.wait_for_page(), "Grant access")
                with mock.patch.object(self.story, "until") as wait, self.assertRaises(walk.Failed):
                    self.story.on_page(self.one, "find-page-element", {"name": "Example"})
                wait.assert_not_called()
                self.assertEqual([call["target"]["address"]["action"] for call in self.calls],
                                 ["read_page"])

    def test_browser_poll_hides_transport_details_and_rechecks_the_visible_reader(self):
        with mock.patch.object(self.session, "state_dump", side_effect=walk.Failed(
                f"https://example.invalid/private account=Orchard secret=fictional {WORKSPACE}")):
            with self.assertRaises(walk.Failed) as failure:
                self.wait_for_page()
            self.assertEqual(str(failure.exception), "Could not verify the Nextcloud sign-in page "
                             "(unverified Browser workspace binding)")
        self.assertEqual(self.calls, [])

        def covered(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}):
                self.window["surface"]["covered_by"] = [[0, 0, 400, 300]]
            return reply

        self.session.control = covered
        self.value = {"ok": True, "outline": "Grant access"}
        with self.assertRaisesRegex(walk.Failed, "could not reverify the Browser page"):
            self.wait_for_page()
        self.assertEqual(len(self.calls), 1)

    def test_browser_poll_rejects_a_reader_change_during_the_read(self):
        def switched(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}):
                self.state["peers"]["own"]["publisher"] = "other-device"
            return reply

        self.session.control = switched
        self.value = {"ok": True, "outline": "Grant access"}
        with self.assertRaisesRegex(walk.Failed, "could not reverify the Browser page"):
            self.wait_for_page()
        self.assertEqual(len(self.calls), 1)

    def test_page_wait_requires_a_fresh_receipt_even_when_the_words_match(self):
        def delayed(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}) and len(self.calls) == 1:
                reply["message"]["Receipt"]["invocation"] = "previous"
                self.value = {"ok": True, "outline": "Connect to your account"}
            return reply

        self.session.control = delayed
        self.value = {"ok": True, "outline": "Grant access"}
        with self.assertRaisesRegex(walk.Failed, "no matching completed Browser reply"):
            self.wait_for_page()
        self.assertEqual(len(self.calls), 1)
        self.calls.clear()
        self.value = {"ok": True, "outline": "Grant access"}
        self.assertEqual(self.wait_for_page(1), "Connect to your account")
        self.assertEqual([c["target"]["address"]["action"] for c in self.calls], ["read_page"] * 2)

    def test_page_wait_rechecks_the_provider_before_recognizing_the_step(self):
        def replaced(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}):
                self.page["providers"][0]["provider"] = self.row["provider"] = "13"
            return reply

        self.session.control = replaced
        self.value = {"ok": True, "outline": "Grant access"}
        with self.assertRaisesRegex(walk.Failed, "could not reverify the Browser page"):
            self.wait_for_page()
        self.assertEqual([c["target"]["provider"] for c in self.calls], ["12"])
        self.assertEqual(self.wait_for_page(), "Grant access")
        self.assertEqual([c["target"]["provider"] for c in self.calls], ["12", "13"])

    def test_a_page_without_a_saved_address_requires_a_unique_live_target_in_either_order(self):
        self.window["resource"] = None
        self.assertEqual(self.story.page_says(self.one), "First section")
        sibling = copy.deepcopy(self.row)
        other = "tl:so.tilo.browser:other"
        sibling["resource"]["id"] = other
        sibling["action"]["address"]["resource"] = other
        sibling["action"]["semantic_identity"]["key"] = other
        for rows in ([self.row, sibling], [sibling, self.row], [self.row, self.row], []):
            self.page["rows"] = rows
            self.assertEqual(self.story.page_says(self.one), "")
        self.assertEqual(len(self.calls), 1)

    def test_browser_story_refuses_the_wrong_reader_window_or_workspace_before_calling(self):
        for obj, change in (
            (self.state, {"peers": None}), (self.state["peers"], {"own": {}}),
            (self.state["peers"]["own"], {"agent": True}),
            (self.state["peers"]["own"], {"user": None}),
            (self.state["peers"]["own"], {"publisher": ""}),
            (self.state["chrome"], {"session_locked": True}),
            (self.state["workspace_tree"], {"active": OTHER_WORKSPACE}),
            (self.window, {"active": False}), (self.window, {"window": 2}),
            (self.window, {"app_id": "so.tilo.settings"}),
            (self.window, {"resource": "tl:so.tilo.browser:another"}),
            (self.window, {"item": "tl:so.tilo.browser:another"}),
        ):
            with self.subTest(field=next(iter(change))), mock.patch.dict(obj, change):
                self.assertEqual(self.story.page_says(self.one), "")
        self.windows.append(dict(self.window, active=False, window=2, tab=6))
        self.assertEqual(self.story.page_says(self.one), "")
        self.windows.clear()
        self.assertEqual(self.story.page_says(self.one), "")
        self.assertEqual(self.calls, [])

    def test_browser_story_refuses_a_stale_or_nonreading_offer(self):
        peer, = self.page["providers"]
        action = self.row["action"]
        for obj, change in (
            (self.page, {"providers": [peer, dict(peer, provider="13")]}),
            (self.page, {"revision": ""}), (self.page, {"unavailable": "refused"}),
            (peer, {"workspace": OTHER_WORKSPACE}), (peer, {"live": False}),
            (peer, {"app_id": "other"}), (self.row, {"provider": "13"}),
            (self.row, {"app_id": "other"}), (self.row, {"action": None}),
            (self.row["resource"], {"id": "browser.page"}),
            (self.row["resource"], {"kind": "tl.so.tilo.browser.Browser"}),
            (action, {"resource_kind": "other"}), (action, {"semantic_identity": None}),
            (action, {"kind": "Effect"}), (action, {"locus": "other"}),
            (action["address"], {"resource": "tl:so.tilo.browser:other"}),
            (action["address"], {"action": "read_page_changes"}),
            (action["address"], {"action": "read-page"}),
            (action["contract"], {"kind": "undoable"}), (action["contract"], {"tags": []}),
            (action["contract"], {"availability": {"state": "unavailable"}}),
            (action["contract"], {"confirmation": {"mode": "confirm"}}),
            (action, {"params": [{"name": "other", "required": True}]}),
        ):
            with self.subTest(field=next(iter(change))), mock.patch.dict(obj, change):
                self.assertEqual(self.story.page_says(self.one), "")
        self.assertEqual(self.calls, [])

    def test_a_page_without_a_saved_address_rejects_an_alias_even_with_matching_metadata(self):
        self.window["resource"] = None
        browser = HERE.parents[1] / "apps/tl/browser"
        source = (browser / "app.tl").read_text()
        self.assertRegex(source, r"(?m)^root browser: Browser$")
        self.assertRegex(source, r"action read_page\(\s*p: Page,")
        root_type = re.search(r"(?m)^Browser = (\w+)$", (browser / "app.ids").read_text())[1]
        root = f"tl:so.tilo.browser:root-{root_type}"
        for resource in ("", "browser.page", "tl:so.tilo.browser", root,
                         "tl:so.tilo.browser:root-other", "tl:so.tilo.other:story-page"):
            self.row["resource"]["id"] = resource
            self.row["action"]["address"]["resource"] = resource
            self.row["action"]["semantic_identity"]["key"] = resource
            self.assertEqual(self.story.page_says(self.one), "")
        self.assertEqual(self.calls, [])

        # A Page below the root is still a separate resource.
        child = f"{root}/story-page"
        self.row["resource"]["id"] = child
        self.row["action"]["address"]["resource"] = child
        self.row["action"]["semantic_identity"]["key"] = child
        self.assertEqual(self.story.page_says(self.one), "First section")
        self.assertEqual(self.calls[0]["target"]["address"]["resource"], child)

    def test_refused_page_read_exposes_no_private_text(self):
        def refused(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}):
                reply["message"]["Receipt"]["status"] = {
                    "Rejected": {"error": {"Unavailable": "private marker"}}}
            return reply

        self.session.control = refused
        self.assertEqual(self.story.page_says(self.one), "")
        with self.assertRaises(walk.Failed) as denied:
            self.story.on_page(self.one, "read-page")
        self.assertNotIn("private marker", str(denied.exception))
        self.assertEqual(len(self.calls), 2)

    def test_browser_story_rechecks_the_owner_before_invoking_and_after_reading(self):
        def moved(request):
            reply = self.control(request)
            if "CatalogueRequest" in request.get("message", {}):
                self.state["peers"]["own"]["user"] = "another"
            return reply

        self.session.control = moved
        self.assertEqual(self.story.page_says(self.one), "")
        self.assertEqual(self.calls, [])

        def replaced(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}):
                self.page["providers"][0]["provider"] = self.row["provider"] = "13"
            return reply

        self.session.control = replaced
        self.assertEqual(self.story.page_says(self.one), "")
        self.assertEqual(len(self.calls), 1)

    def test_only_a_correlated_successful_outline_can_advance_the_story(self):
        self.value = {"ok": False, "outline": "Grant access", "message": "private marker"}
        self.assertEqual(self.story.page_says(self.one), "")
        self.assertNotIn("private marker", self.story.page_shown(self.one))
        self.value = {"ok": True, "title": "Grant access"}
        self.assertEqual(self.story.page_says(self.one), "")
        self.value["outline"] = "private marker"
        self.assertNotIn("private marker", self.story.page_shown(self.one))

        def stale(request):
            reply = self.control(request)
            if "Invoke" in request.get("message", {}):
                reply["message"]["Receipt"]["invocation"] = "previous"
            return reply

        self.session.control = stale
        self.assertEqual(self.story.page_says(self.one), "")
        self.assertEqual(len(self.calls), 5)

    def test_observation_never_converts_or_sends_an_incompatible_sign_in_argument(self):
        for op in ("fill-page-secret", "fill_page_secret", "read-page", "read_page"):
            with self.subTest(op=op), self.assertRaises(walk.Failed) as denied:
                self.story.on_page(self.one, op, {"text": "private marker"})
            self.assertNotIn("private marker", str(denied.exception))
        self.assertEqual(self.calls, [])


def client_control(session, request):
    """Model the socket, keeping guarded dispatch separate from bare pointer input."""
    if request["op"] == "list_targets" and "client" in request:
        return {"targets": session.targets(), "stamp": "ab" * 32}
    if (request["op"] == "click_window_at" and request.get("stamp") == "ab" * 32
            and type(request.get("target")) is int):
        return session.guarded(request["x"], request["y"], request["button"])
    raise AssertionError("unexpected client request")


class LiveRows(unittest.TestCase):
    def setUp(self):
        from unittest.mock import Mock
        self.window = {"app_id": "example", "workspace_id": WORKSPACE, "window": 2, "tab": 8, "rect": [200, 80, 500, 300],
                       "active": True, "frames": 5, "surface": {
                           "mapped": True, "geometry": [200, 120, 500, 260], "covered_by": [],
                           "effect": {"offset": [0, 0], "scale": 1, "opacity": 1},
                           "buffer": {"size": [500, 260]}}}
        self.session = Mock()
        self.session.guarded.return_value = {"ok": {}}
        self.session.control.side_effect = lambda req: client_control(self.session, req)
        self.session.presented_frames.side_effect = lambda: self.window["frames"]
        self.listing = {"identity": "list", "pressable": True, "name": "Entries", "role": "List",
                        "rect": [220, 150, 440, 210], "shown": [220, 150, 440, 210], "actions": ["activate"]}
        self.row = {"identity": "open", "name": "one", "rect": [220, 330, 470, 60],
                    "role": "ListItem", "actions": ["activate", "show-context-menu"],
                    "shown": [220, 330, 460, 45], "pressable": True}
        self.session.targets.return_value = [self.listing, self.row]

    def press(self, verify=lambda: None):
        return walk.press_live_row(self.session, lambda: self.window, "one", "open", "list", verify)

    def test_shell_affordances_do_not_decide_where_the_pointer_is_routed(self):
        self.window.update(workspace_id=WORKSPACE, workspace="Same name")
        # A shell layout container and the well itself are addressable over the whole client.
        area = self.window["surface"]["geometry"]
        shell = [{"name": name, "shown": area, "rect": area, "pressable": True}
                 for name in ("layout", "8")]
        self.session.targets.return_value = [*shell, self.listing, self.row]
        presses = []

        def control(req):
            self.assertEqual(req["client"], {"window": 2, "tab": 8, "workspace": WORKSPACE,
                                             "app_id": "example", "geometry": area})
            if req["op"] == "list_targets":
                return {"targets": [self.listing, self.row], "stamp": "ab" * 32}
            presses.append(req)
            return {"ok": {}}

        self.session.control.side_effect = control
        self.press()
        press, = presses
        self.assertEqual((press["op"], press["stamp"], press["x"], press["y"]),
                         ("click_window_at", "ab" * 32, 440, 345))
        self.assertEqual(press["target"], 1)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_an_unbound_listing_or_failed_route_never_falls_back_to_click_at(self):
        controls = [self.listing, self.row]
        for reply in ({"targets": controls}, {"targets": controls, "stamp": ""},
                      {"targets": controls, "stamp": "ab" * 32, "error": "failed"}):
            self.session.control.side_effect = lambda req: reply
            with self.subTest(reply=reply), self.assertRaises(walk.Failed):
                self.press()
        sent = []

        def refused(req):
            if req["op"] == "list_targets":
                return {"stamp": "ab" * 32, "targets": controls}
            sent.append(req["op"])
            raise walk.Refused(req["op"], {"code": "shell_surface", "message": "private label"})

        self.session.control.side_effect = refused
        with self.assertRaisesRegex(walk.Failed, "shell_surface") as failure:
            self.press()
        self.assertNotIn("private label", str(failure.exception))
        self.assertIn("control #1", str(failure.exception))
        self.assertEqual(sent, ["click_window_at"])
        self.session.click_at.assert_not_called()

    def test_a_final_context_click_refusal_never_retries(self):
        requests = []

        def control(request):
            requests.append(request["op"])
            if request["op"] == "click_window_at":
                self.assertEqual(request["button"], "right")
                raise walk.Refused("click_window_at", {"code": "client_changed"})
            return client_control(self.session, request)

        self.session.control.side_effect = control
        with self.assertRaises(walk.Failed) as failure:
            walk.press_live_row(self.session, lambda: self.window, "one", "open", "list",
                                lambda: None, context_menu=True)
        self.assertEqual(str(failure.exception), "client refused the context press (client_changed)")
        self.assertEqual(requests, ["list_targets"] * 3 + ["click_window_at"])
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_context_press_distinguishes_a_changed_stamp_from_movement(self):
        for case in ("client stamp", "row bounds", "row bounds, client stamp",
                     "surface readiness", "stable"):
            with self.subTest(case=case):
                controls = [self.listing, self.row]
                last = copy.deepcopy(controls)
                if "row bounds" in case:
                    last[1]["rect"][1] -= 1
                reads = [{"targets": controls, "stamp": "ab" * 32}] * 2 + [
                    {"targets": last, "stamp": ("cd" if "client stamp" in case else "ab") * 32}]
                window = copy.deepcopy(self.window)
                calls = []

                def control(request):
                    calls.append(request["op"])
                    if request["op"] == "list_targets":
                        return reads.pop(0)
                    return client_control(self.session, request)

                def verify():
                    self.assertEqual(calls, ["list_targets"] * 2)
                    if case == "surface readiness":
                        window["surface"]["buffer"]["size"] = [1, 1]

                def press():
                    return walk.press_live_row(self.session, lambda: window, "one", "open",
                                               "list", verify, context_menu=True)

                self.session.control.side_effect = control
                if case == "stable":
                    press()
                    self.session.guarded.assert_called_once_with(440, 345, "right")
                    self.assertEqual(calls, ["list_targets"] * 3 + ["click_window_at"])
                else:
                    with self.assertRaises(walk.Failed) as failure:
                        press()
                    expected = ("row visibility or surface readiness lost before the press"
                                if case == "surface readiness" else
                                f"row press withheld before dispatch, changed {case}")
                    self.assertEqual(str(failure.exception), expected)
                    self.assertEqual(calls, ["list_targets"] * 3)
                    self.session.guarded.assert_not_called()
                self.session.click_at.assert_not_called()

    def test_equal_row_bounds_do_not_authorize_a_changed_client_frame(self):
        controls = [self.listing, self.row]
        self.session.control.side_effect = [
            {"targets": controls, "stamp": stamp * 32} for stamp in ("ab", "ab", "cd")]
        with self.assertRaises(walk.Failed):
            self.press()
        self.assertTrue(all(call.args[0]["op"] == "list_targets"
                            for call in self.session.control.call_args_list))
        self.session.click_at.assert_not_called()

    def test_a_well_in_motion_resets_stability_and_is_fatal_at_dispatch(self):
        controls = {"targets": [self.listing, self.row], "stamp": "ab" * 32}
        moving = walk.Refused("list_targets", {"code": "client_not_at_origin"})
        self.session.control.side_effect = [controls, moving, controls, controls, moving]
        with self.assertRaisesRegex(walk.Failed, "client_not_at_origin"):
            self.press()
        self.assertEqual([call.args[0]["op"] for call in self.session.control.call_args_list],
                         ["list_targets"] * 5)
        self.session.guarded.assert_not_called()
        self.session.click_at.assert_not_called()

    def test_a_menu_only_row_cannot_open_and_an_activation_cannot_show_a_menu(self):
        for right, action in [(False, "show-context-menu"), (True, "activate")]:
            self.row["actions"] = [action]
            with self.subTest(action=action), self.assertRaisesRegex(walk.Failed, "offers no"):
                walk.press_live_row(self.session, lambda: self.window, "one", "open", "list",
                                    lambda: None, context_menu=right)
        self.session.guarded.assert_not_called()
        self.session.click_at.assert_not_called()

    def test_an_unlabelled_client_obstruction_reports_safe_geometry_only(self):
        overlay = dict(self.row, name="private", identity=None, shown=[420, 320, 80, 60])
        self.session.targets.return_value.append(overlay)
        with self.assertRaisesRegex(walk.Failed, "control #2") as failure:
            self.press()
        self.assertIn("(420, 320, 80, 60)", str(failure.exception))
        self.assertNotIn("private", str(failure.exception))
        self.session.guarded.assert_not_called()
        self.session.click_at.assert_not_called()

    def test_scrolled_window_origin_and_list_clip_bound_the_single_press(self):
        result = self.press()
        self.assertEqual(result["shown"], (220, 330, 440, 30))
        self.session.guarded.assert_called_once_with(440, 345, "left")
        self.session.click_at.assert_not_called()
        result = walk.into_view(self.session, "one", self.window, self.row)
        self.assertEqual(result["shown"], [220, 330, 460, 45])
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_called_once()

    def test_after_a_wheel_the_pressed_row_is_the_one_the_window_now_shows(self):
        self.row.update(rect=[220, 425, 440, 30], shown=None)

        def scroll(request):
            if request["op"] != "scroll":
                return client_control(self.session, request)
            self.assertEqual(request["op"], "scroll")
            self.assertLess(request["dy"], 0)
            self.assertEqual(request["y"], 250)
            self.window["frames"] += 1
            self.row.update(rect=[220, 280, 440, 30], shown=[220, 280, 440, 30])
            return {"ok": {}}

        self.session.control.side_effect = scroll
        self.assertTrue(self.press()["scrolled"])
        self.session.guarded.assert_called_once_with(440, 295, "left")
        self.assertEqual(sum(call.args[0]["op"] == "scroll" for call in self.session.control.call_args_list), 1)

    def test_disappearance_after_a_turn_cannot_fall_back_to_a_label_or_old_rect(self):
        self.row.update(rect=[220, 425, 440, 30], shown=None)

        def scroll(request):
            if request["op"] != "scroll":
                return client_control(self.session, request)
            self.window["frames"] += 1
            self.session.targets.return_value = [self.listing, dict(self.row, identity="other")]
            return {"ok": {}}

        self.session.control.side_effect = scroll
        with self.assertRaises(walk.Failed):
            self.press()
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_row_failure_reports_only_the_sample_phase_and_counts(self):
        good = [self.listing, self.row]
        disabled = dict(self.row, actions=[], pressable=False)
        for phase, before, targets, counts in [
            ("initial", 0, [self.listing], (0, 0, 0, 1, 1, 1)),
            ("initial", 0, [*good, dict(self.row, shown=None)], (2, 1, 1, 1, 1, 1)),
            ("initial", 0, [self.listing, disabled], (1, 1, 0, 1, 1, 1)),
            ("initial", 0, [dict(self.listing, shown=None), self.row], (1, 1, 1, 1, 0, 0)),
            ("stabilizing", 1, [self.row], (1, 1, 1, 0, 0, 0)),
            ("final", 2, [*good, dict(self.listing)], (1, 1, 1, 2, 2, 2)),
        ]:
            with self.subTest(phase=phase, counts=counts):
                self.session.targets.reset_mock()
                self.session.targets.side_effect = [good] * before + [targets]
                verify = mock.Mock()
                with self.assertRaises(walk.Failed) as failure:
                    self.press(verify)
                expected = (
                    f"expected one enabled row (phase={phase}, rows={counts[0]}, "
                    f"drawn_rows={counts[1]}, pressable_drawn_rows={counts[2]}, "
                    f"lists={counts[3]}, drawn_lists={counts[4]}, pressable_drawn_lists={counts[5]})"
                )
                self.assertTrue(str(failure.exception) == expected, "unexpected diagnostic shape")
                self.assertEqual(self.session.targets.call_count, before + 1)
                self.assertEqual(verify.call_count, int(phase == "final"))
                self.session.guarded.assert_not_called()
                self.session.click_at.assert_not_called()

    def test_missing_row_during_scroll_reports_the_refresh(self):
        self.row.update(rect=[220, 425, 440, 30], shown=None)
        self.session.targets.side_effect = [[self.listing, self.row], [self.listing]]

        def scroll(request):
            if request["op"] != "scroll":
                return client_control(self.session, request)
            self.window["frames"] += 1
            return {"ok": {}}

        self.session.control.side_effect = scroll
        with self.assertRaises(walk.Failed) as failure:
            self.press()
        self.assertTrue(str(failure.exception) == (
            "expected one enabled row (phase=scroll, rows=0, drawn_rows=0, "
            "pressable_drawn_rows=0, lists=1, drawn_lists=1, pressable_drawn_lists=1)"
        ), "unexpected scroll diagnostic shape")
        self.assertEqual(self.session.targets.call_count, 2)
        self.session.guarded.assert_not_called()
        self.session.click_at.assert_not_called()

    def test_last_sample_must_still_show_the_same_enabled_unobstructed_row(self):
        for change in ({"shown": None}, {"name": "other"}, {"identity": "other"},
                       {"rect": [220, 325, 470, 60]}, {"pressable": False, "actions": []},
                       {"actions": []}, {"actions": ["unknown"]}, {"role": None}):
            self.session.targets.return_value = [self.listing, self.row]
            with self.subTest(change=change), self.assertRaises(walk.Failed):
                self.press(lambda: setattr(self.session.targets, "return_value",
                                           [self.listing, dict(self.row, **change)]))
        for extra in (dict(self.row), dict(self.row, name="popup", identity="reply")):
            self.session.targets.return_value = [self.listing, self.row, extra]
            with self.assertRaises(walk.Failed):
                self.press()
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_changed_active_window_or_popup_at_the_final_sample_gets_no_press(self):
        for changed in ({"active": False}, {"tab": 9}, {"window": 3}, {"app_id": "elsewhere"},
                        {"workspace_id": OTHER_WORKSPACE},
                        {"surface": dict(self.window["surface"], covered_by=[4])},
                        {"surface": dict(self.window["surface"], mapped=False)}):
            initial = self.window.copy()
            with self.subTest(change=changed), self.assertRaises(walk.Failed):
                self.press(lambda: self.window.update(changed))
            self.window = initial
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_a_reflow_and_adjacent_row_require_new_stable_bounds(self):
        first = dict(self.row, rect=[220, 210, 400, 36], shown=[220, 210, 400, 36])
        adjacent = dict(first, name="two")
        current = [self.listing, adjacent, self.row]
        self.session.targets.side_effect = [[self.listing, first], current, current, current]
        self.press()
        self.session.guarded.assert_called_once_with(440, 345, "left")

    def test_a_different_surface_origin_rejects_the_final_sample(self):
        def translate():
            self.window["surface"]["geometry"] = [800, 120, 500, 260]
        with self.assertRaises(walk.Failed):
            self.press(translate)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_failed_wheel_ack_is_final_even_if_the_row_moves(self):
        self.row.update(rect=[220, 425, 440, 30], shown=None)
        def scroll(request):
            if request["op"] != "scroll":
                return client_control(self.session, request)
            self.window["frames"] += 1
            self.row.update(rect=[220, 280, 440, 30], shown=[220, 280, 440, 30])
            return {"ok": {}, "error": "uncertain"}
        self.session.control.side_effect = scroll
        with self.assertRaisesRegex(walk.Failed, "not acknowledged"):
            self.press()
        self.assertEqual(sum(call.args[0]["op"] == "scroll" for call in self.session.control.call_args_list), 1)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_an_uncertain_pointer_result_does_not_repeat_the_open(self):
        self.session.guarded.return_value = {"ok": {}, "error": "uncertain"}
        with self.assertRaisesRegex(walk.Failed, "not acknowledged"):
            self.press()
        self.session.guarded.assert_called_once()


class FilesDispatch(unittest.TestCase):
    def setUp(self):
        from unittest.mock import Mock
        spec = walk.load_walk("files")[1]
        self.app, self.root = "so.tilo.file-explorer", "tl:so.tilo.file-explorer:root-rbuvwnu3"
        self.ops = {s["id"]: s["ops"] for s in spec["steps"]}
        self.session = Mock()
        self.driver = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"),
                                session=self.session)
        self.driver.step_on = None
        self.window = wire_window(self.app)
        self.session.state_dump.return_value = wire_state(self.window)
        self.session.windows.return_value = [self.window]
        self.session.control.side_effect = self.control
        self.peer = "12"
        self.folder = "Archive"
        self.offered = [live_action(self.app, resource, op, args)
                        for resource in ("tl:" + self.app, self.root)
                        for op, args in [("read", []), ("selected_entries", []),
                                         ("clipboard_status", []), ("key_on", ["focused", "key"])]]
        self.calls = []
        self.command, = [op for op in self.ops["copy-paste"] if "do_app" in op]
        self.responses = {"selected_entries": [], "clipboard_status": '{"paths":["walk.png"],"cut":false}'}

    def control(self, request):
        if "op" in request:
            return client_control(self.session, request)
        message = request["message"]
        if "CatalogueRequest" in message:
            return live_page(self.offered, self.app, peer=self.peer)
        call = message["Invoke"]
        self.calls.append(call)
        op = call["target"]["address"]["action"]
        self.responses["read"] = {"item": self.root, "fields": {"sessions": {"count": 1, "items": [
            {"fields": {"here": self.folder}}]}}}
        output = {"value": self.responses[op]} if op in self.responses else {}
        return walk.real_apps.frame({"Receipt": {"invocation": call["invocation"],
                                                  "status": {"Completed": {"output": output}}}})

    def test_tab_membership_does_not_follow_the_workspace_label(self):
        from unittest.mock import patch
        self.window["workspace"] = "Renamed"
        self.driver.op_files_here(self.folder)
        self.assertEqual(self.driver.files_instance, (1, 5, WORKSPACE, self.peer))
        self.calls.clear()
        switched = wire_state(self.window, workspace=OTHER_WORKSPACE)
        switched["held_workspaces"].append({"workspace": WORKSPACE})
        with patch.object(self.session, "state_dump", return_value=switched):
            with self.assertRaises(walk.Failed):
                self.driver.op(self.command)
        self.assertEqual(self.calls, [])

    def test_only_the_current_mapped_surface_can_read_the_list(self):
        from unittest.mock import patch
        for change in ("wrong_owner", "closed", "stale", "foreign", "other_group", "replaced",
                       "duplicate", "hidden_tree", "wrong_id_field", "unheld", "locked", "tab_switched"):
            state = wire_state(self.window)
            tree = state["workspace_tree"]
            ws, = tree["workspaces"]
            strip, = ws["strips"]
            group, = strip["window_groups"]
            tab, = group["tabs"]
            if change == "wrong_owner":
                ws["id"] = OTHER_WORKSPACE
            elif change == "closed":
                group["tabs"] = []
            elif change == "stale":
                tab["tile"] = {"LocalApp": {"app_id": self.app, "label": "Files", "note": ""}}
            elif change == "foreign":
                tab["tile"]["Foreign"]["app_id"] = "so.tilo.store"
            elif change == "other_group":
                group["id"] += 1
            elif change == "replaced":
                tab["tile"]["Foreign"]["surface_id"] += 1
            elif change == "duplicate":
                tree["workspaces"].append(dict(ws, id=OTHER_WORKSPACE))
            elif change == "hidden_tree":
                # A scoped state dump can retain the held ID but omit the layout.
                tree["workspaces"] = []
            elif change == "wrong_id_field":
                ws["workspace"] = ws.pop("id")
            elif change == "unheld":
                state["held_workspaces"] = []
            elif change == "locked":
                state["chrome"]["session_locked"] = True
            elif change == "tab_switched":
                group["tabs"].append(dict(tab, id=99))
                group["active_tab"] = 99
            with self.subTest(change=change), patch.object(self.session, "state_dump", return_value=state):
                with self.assertRaises(walk.Failed):
                    self.driver.op_files_here(self.folder)
        self.assertEqual(self.calls, [])

    def test_filtered_and_unfiltered_windows_bind_the_same_foreign_tab(self):
        # Exercise the real session adapters, including their different response envelopes.
        from unittest.mock import Mock
        handler = wire_window("so.tilo.pdf-viewer", window=12, tab=14, group=18, title="PDF")
        dormant = wire_window("so.tilo.video", window=15, tab=16, active=False)
        held = [self.window, dormant]
        state = wire_state(*held)
        session = walk.Session(Path("/nonexistent"))
        self.driver.session = session

        def control(req):
            if req.get("op") == "state_dump":
                return {"state": state}
            if req.get("op") == "windows":
                listed = [w for w in held if "app_id" not in req or req["app_id"] == w["app_id"]]
                return {"answer": {"windows": listed, "frames": 15}}
            return self.control(req)

        session.control = Mock(side_effect=control)
        self.driver.op_files_here(self.folder)
        self.driver.opening_file = handler["app_id"]
        held[:] = [dict(self.window, active=False), handler]
        state = wire_state(*held)
        self.assertEqual(self.driver.op_wait_window(handler["app_id"])["tab"], 14)
        session.control.assert_any_call({"op": "windows", "app_id": self.app})
        session.control.assert_any_call({"op": "windows"})
        # The same display name, different workspace. Both IDs are held.
        target = state["workspace_tree"]["workspaces"][0]
        moved = target["strips"][0]["window_groups"].pop()
        state["workspace_tree"]["workspaces"].append({
            "id": OTHER_WORKSPACE, "strips": [{"id": 8, "name": "", "window_groups": [moved]}]})
        state["held_workspaces"].append({"workspace": OTHER_WORKSPACE})
        with self.assertRaises(walk.Failed):
            self.driver.op_wait_window(handler["app_id"])

    def handler_read(self, step, root_id, answer):
        """A file opened in another tab, with both addresses for its root action."""
        read, = [op["read"] for op in self.ops[step] if "read" in op]
        app = self.ops[step][0]["files_row"]["opens"]
        root = f"tl:{app}:root-{root_id}"
        marker = read["record"]["with_action"] if "record" in read else read["operation"]
        handler = wire_window(app, window=11, tab=15, title="walk")
        self.held = [dict(self.window, active=False), handler]
        self.offered = [live_action(app, "tl:" + app, marker), live_action(app, root, marker),
                        live_action(app, root, "read")]
        self.result = {"item": root, "fields": answer} if "record" in read else answer
        self.calls.clear()
        self.driver.session = walk.Session(Path("/nonexistent"))
        self.driver.session.control = self.handler_control
        self.driver.opening_file = app
        self.driver.files_instance = (1, 5, WORKSPACE, "7")
        self.driver.op_wait_window(app)
        return dict(read, within=0), root

    def handler_control(self, req):
        if req.get("op") == "state_dump":
            return {"state": wire_state(*self.held)}
        if req.get("op") == "windows":
            return {"answer": {"windows": [w for w in self.held
                                           if "app_id" not in req or w["app_id"] == req["app_id"]]}}
        if "CatalogueRequest" in req["message"]:
            return live_page(self.offered, self.driver.opening_file, peer=self.peer)
        call = req["message"]["Invoke"]
        self.calls.append(call)
        output = {"value": self.result}
        return walk.real_apps.frame({"Receipt": {"invocation": call["invocation"],
                                                  "status": {"Completed": {"output": output}}}})

    def test_file_handlers_read_the_live_document_in_either_catalogue_order(self):
        for step, root_id, answer, action in [
                ("video", "pu5odurn", {"clips": {"count": 1, "items": [
                    {"fields": {"title": "walk.mp4"}}]}}, "read"),
                ("hex", "v5bn27jt", {"documents": {"count": 1, "items": [
                    {"fields": {"name": "walk.bin", "length": 7, "opened": 1, "edited": 0}}]}}, "read"),
                ("music", "aymfw7yu", {key: {"count": 1, "items": [{"fields": {"title": "walk"}}]}
                                        for key in ("tracks", "history")}, "read"),
                ("photo", "j45kskqf", {"photos": {"count": 1, "items": [
                    {"fields": {"name": "walk.png", "picture_state": "here"}}]}}, "read"),
                ("code", "a34gxw47", {"files": {"count": 1, "items": [
                    {"fields": {"name": "walk.rs", "text": "fn walked_by_files() {}\n"}}]}}, "read"),
                ("writer", "swntfsuf", "Writer walked this file", "read_content"),
                ("sheets", "lpy3iqko", ["Fruit", "Qty", "Apricots", "7"], "read_cells")]:
            for reverse in [False, True]:
                with self.subTest(step=step, reverse=reverse):
                    read, root = self.handler_read(step, root_id, answer)
                    if reverse:
                        self.offered.reverse()
                        self.held[-1]["resource"] = root + "/entry"
                        self.held[-1]["item"] = root + "/entry"
                    self.driver.op_read(read)
                    call, = self.calls
                    self.assertEqual(call["target"], {"provider": self.peer,
                        "address": {"resource": root, "action": action}})
                    self.assertEqual(call["argument"], {"Json": {"sheet": "walk", "range": "A1:B2"}}
                                     if step == "sheets" else "None")

    def test_files_rejects_empty_or_wrong_media_and_reopened_or_changed_bytes(self):
        def collection(*rows):
            return {"count": len(rows), "items": [{"fields": row} for row in rows]}

        def rejects(step, root, **fields):
            with self.subTest(step=step, fields=fields):
                read, _ = self.handler_read(step, root, fields)
                with self.assertRaises(walk.Failed):
                    self.driver.op_read(read)
                self.assertEqual(len(self.calls), 1)

        rejects("video", "pu5odurn", clips=collection())
        rejects("video", "pu5odurn", clips=collection({"title": "old.mp4"}))
        rejects("music", "aymfw7yu", history=collection({"title": "walk"}),
                tracks=collection({"title": "old"}))
        document = {"name": "walk.bin", "length": 7, "opened": 1, "edited": 0}
        rejects("hex", "v5bn27jt", documents=collection(document, document))
        for change in ({"opened": 2}, {"name": "old.bin"}, {"length": 8}, {"edited": 1}):
            rejects("hex", "v5bn27jt", documents=collection({**document, **change}))

    def test_viewer_outcomes_belong_to_the_opened_client_only(self):
        def target(name, shown=True):
            rect = [40, 112, 32, 32]
            return {"name": name, "role": "Label", "actions": [], "pressable": False,
                    "rect": rect, "shown": rect if shown else None}

        def control(req):
            if req["op"] != "list_targets":
                return self.handler_control(req)
            self.assertEqual(req["client"], {"window": 11, "tab": 15, "app_id": app,
                                             "workspace": WORKSPACE, "geometry": [0, 52, 1280, 662]})
            return {"stamp": "ab" * 32, "targets": visible}

        for step, root in (("hex", "v5bn27jt"), ("music", "aymfw7yu"), ("video", "pu5odurn")):
            self.handler_read(step, root, {})
            app = self.driver.opening_file
            self.driver.session.control = control
            checks = [op for op in self.ops[step] if "files_shown" in op]
            self.assertEqual(len(checks), 3 if step == "hex" else 1)
            for op in checks:
                spec = op["files_shown"]
                names = spec["see"] + spec.get("once", [])
                visible = [target(name) for name in names]
                self.driver.op(op)
                for name in names:
                    with self.subTest(step=step, missing=name), self.assertRaises(walk.Failed):
                        visible = [target(n, n != name) for n in names]
                        self.driver.op(op)
                visible = [dict(target(n), shown=[1500, 100, 30, 30]) for n in names]
                with self.assertRaises(walk.Failed):
                    self.driver.op(op)
                for extra in spec.get("absent", []) + spec.get("once", []):
                    visible = [target(n) for n in names] + [target(extra, False)]
                    self.driver.op(op)
                    visible.append(target(extra))
                    with self.subTest(step=step, extra=extra), self.assertRaises(walk.Failed):
                        self.driver.op(op)
            visible = [target(n) for n in names]
            original = self.held[-1]
            for change in ({"app_id": "so.tilo.other"}, {"window": 12}, {"tab": 16},
                           {"active": False}):
                self.held[-1] = dict(original, **change)
                with self.subTest(change=change), self.assertRaises(walk.Failed):
                    self.driver.op(op)
            self.assertFalse(self.calls)

    def test_hex_search_needs_one_visible_next_match_even_with_a_closed_menu(self):
        result, = [op["must"] for op in self.ops["hex"] if "must" in op]
        check, = [op["count"] for op in self.ops["hex"]
                  if op.get("count", {}).get("see") == "Next match"]
        hidden = {"name": "Next match", "shown": None}
        button = {"name": "Next match", "rect": [40, 112, 32, 32]}
        found = {"name": "1 of 1", "rect": [80, 120, 26, 16]}
        for controls in ([hidden, button], [button, hidden]):
            self.session.targets.return_value = [found, *controls]
            self.driver.op_must(dict(result, within=0))
            self.driver.op_count(check)
        for controls in ([hidden], [button, button]):
            self.session.targets.return_value = [found, *controls]
            with self.assertRaises(walk.Failed):
                self.driver.op_count(dict(check, within=0))
        self.session.targets.return_value = [button]
        with self.assertRaises(walk.Failed):
            self.driver.op_must(dict(result, within=0))

    def test_unbound_file_handler_reads_never_dispatch(self):
        for change in ("alias_only", "missing_read", "wrong_marker_peer", "wrong_read_peer",
                       "duplicate", "other_document", "wrong_resource", "replaced", "wrong_owner",
                       "missing_root", "other_root", "missing_window_resource", "missing_item",
                       "malformed_item", "ambiguous_provider"):
            with self.subTest(change=change):
                read, root = self.handler_read("photo", "j45kskqf", {})
                alias, marker, reader = self.offered
                if change == "alias_only":
                    self.offered = [alias, reader]
                elif change == "missing_read":
                    self.offered.pop()
                elif change == "wrong_marker_peer":
                    marker["provider"] = "9"
                elif change == "wrong_read_peer":
                    reader["provider"] = "9"
                elif change == "duplicate":
                    self.offered.append(reader)
                elif change == "other_document":
                    self.offered.append(live_action(marker["app_id"], root + "/other", "import_photo"))
                elif change == "wrong_resource":
                    reader["resource"]["id"] = root + "/other"
                elif change == "replaced":
                    self.held[-1]["tab"] += 1
                elif change == "wrong_owner":
                    self.held[-1]["resource"] = "tl:so.tilo.photos:root-other"
                elif change == "missing_root":
                    del read["handler_root"]
                elif change == "other_root":
                    read["handler_root"] = "tl:so.tilo.photos:root-other"
                elif change == "missing_window_resource":
                    del self.held[-1]["resource"]
                elif change == "missing_item":
                    del self.held[-1]["item"]
                elif change == "malformed_item":
                    self.held[-1]["item"] = [root]
                else:
                    app = marker["app_id"]
                    other = {"app_id": app, "workspace": WORKSPACE, "provider": "13", "live": True}
                    self.driver.session.control = lambda req: (
                        live_page(self.offered, app, other=[other])
                        if "CatalogueRequest" in req.get("message", {}) else self.handler_control(req))
                self.offered.reverse()
                with self.assertRaises(walk.Failed):
                    self.driver.op_read(read)
                self.assertEqual(self.calls, [])

    def test_file_handler_rejects_stale_results_without_trying_the_alias(self):
        for change in ("peer", "window", "resource", "opened_item", "item", "receipt", "failed"):
            with self.subTest(change=change):
                self.peer = "12"
                read, root = self.handler_read("photo", "j45kskqf", {"photos": {"count": 1,
                    "items": [{"fields": {"name": "walk.png", "picture_state": "here"}}]}})
                self.offered.reverse()

                def control(request):
                    reply = self.handler_control(request)
                    if "Invoke" in request.get("message", {}):
                        if change == "peer":
                            self.peer = "13"
                            for row in self.offered:
                                row["provider"] = self.peer
                        elif change == "window":
                            self.held[-1]["window"] += 1
                        elif change == "resource":
                            self.held[-1]["resource"] = root + "/other"
                        elif change == "opened_item":
                            self.held[-1]["item"] = root + "/other"
                        elif change == "item":
                            self.result["item"] = root + "/other"
                        elif change == "receipt":
                            reply["message"]["Receipt"]["invocation"] = "different"
                        else:
                            reply["message"]["Receipt"]["status"] = {"Failed": {}}
                    return reply

                self.driver.session.control = control
                with self.assertRaises(walk.Failed):
                    self.driver.op_read(read)
                self.assertEqual(len(self.calls), 1)

    def test_a_file_still_loading_cannot_switch_providers_between_reads(self):
        read, _ = self.handler_read("writer", "swntfsuf", "")

        def control(request):
            if "CatalogueRequest" in request.get("message", {}) and self.calls:
                if self.result:
                    self.peer = "13"
                    for row in self.offered:
                        row["provider"] = self.peer
                self.result = "Writer walked this file"
            return self.handler_control(request)

        self.driver.session.control = control
        with self.assertRaisesRegex(walk.Failed, "provider changed between reads"):
            self.driver.op_read(dict(read, within=2))
        self.assertEqual(len(self.calls), 1)

    def test_a_named_strip_with_two_tabs_keeps_the_live_surface(self):
        self.window.update(group=2**63 + 13, tab=2**63 + 17, strip=2**63 + 11)
        sibling = wire_window("so.tilo.video", window=10, tab=12, group=self.window["group"], active=False)
        state = wire_state(sibling, self.window)
        state["workspace_tree"]["workspaces"][0]["strips"][0]["name"] = "Desktop"
        self.window["strip"] = "Desktop"
        self.session.state_dump.return_value = state
        self.assertEqual(self.driver.op_files_here(self.folder)["instance"],
                         (1, self.window["tab"], WORKSPACE, self.peer))

    def test_authoritative_reads_and_stale_shortcut_use_the_same_peer_and_root(self):
        ops = self.ops["copy-paste"]
        i = ops.index(self.command)
        for op in ops[i-2:i+3]:
            self.driver.op(op)
        self.assertEqual([c["target"]["address"]["action"] for c in self.calls],
                         ["selected_entries", "clipboard_status", "read", "key_on",
                          "clipboard_status", "selected_entries"])
        for c in self.calls:
            self.assertEqual(c["target"]["provider"], "12")
            self.assertEqual(c["target"]["address"]["resource"], self.root)
        self.assertEqual(self.calls[0]["argument"], "None")
        self.assertEqual(self.calls[1]["argument"], "None")
        self.assertEqual(self.calls[3]["argument"], {"Json": {"focused": "walk.rtf", "key": "Ctrl+C"}})

    def test_a_live_file_uses_its_row_and_one_press_without_enter_or_selection(self):
        self.folder = ""
        row = self.ops["pdf"][0]
        self.assertIn("files_row", row)
        name, app = row["files_row"]["path"], row["files_row"]["opens"]
        self.window.update(rect=[120, 110, 640, 430], surface={
            "mapped": True, "geometry": [120, 140, 640, 400], "covered_by": [],
            "effect": {"offset": [0, 0], "scale": 1, "opacity": 1}, "buffer": {"size": [640, 400]}})
        self.session.windows.side_effect = lambda ident=None: [] if ident == app else [self.window]
        self.offered.append(live_action(self.app, self.root, "open_entry", ["path"]))
        self.session.targets.return_value = [
            {"identity": self.root + "\x1ftouch_entry", "pressable": True, "name": "Files", "role": "List",
             "actions": ["activate"], "rect": [200, 190, 500, 300], "shown": [200, 190, 500, 300]},
            {"identity": self.root + "\x1fopen_entry", "name": name, "pressable": True,
             "role": "ListItem", "actions": ["activate", "show-context-menu"],
             "rect": [200, 210, 490, 38], "shown": [200, 210, 490, 38]}]
        self.session.guarded.return_value = {"ok": {}}
        result = self.driver.op(row)
        self.assertEqual(result["path"], name)
        self.session.guarded.assert_called_once_with(445, 229, "left")
        self.session.key.assert_not_called()
        self.assertEqual([c["target"]["address"]["action"] for c in self.calls], ["read", "read"])
        self.session.windows.side_effect = None
        self.session.windows.return_value = [
            dict(self.window, active=False), wire_window(app, window=7, tab=22, group=11, title="PDF")]
        self.session.state_dump.return_value = wire_state(*self.session.windows.return_value)
        self.assertEqual(self.driver.op(self.ops["pdf"][1])["tab"], 22)

    def test_an_unbound_or_ambiguous_live_provider_is_not_the_active_document(self):
        for page in [live_page(self.offered, self.app, workspace="other"),
                     live_page(self.offered, self.app, other=[{"workspace": WORKSPACE, "provider": "7",
                                                              "app_id": self.app, "live": True}])]:
            self.session.control.side_effect = lambda req: page
            with self.assertRaises(walk.Failed):
                self.driver.op(self.command)
        self.assertEqual(self.calls, [])

    def test_unrelated_record_or_untyped_clipboard_does_not_count(self):
        def wrong_record(request):
            reply = self.control(request)
            if "Receipt" in reply["message"]:
                self.responses["read"]["item"] = "another"
            return reply
        self.session.control.side_effect = wrong_record
        with self.assertRaises(walk.Failed):
            self.driver.op(self.command)
        self.assertEqual(len(self.calls), 1)
        self.session.control.side_effect = self.control
        self.responses["clipboard_status"] = '{"paths":["walk.png"],"cut":0}'
        ops = self.ops["copy-paste"]
        with self.assertRaises(walk.Failed):
            self.driver.op(ops[ops.index(self.command)-1])

    def test_exact_address_and_matching_id_are_required_on_every_catalogue_page(self):
        from unittest.mock import patch
        for change in ("wrong_peer", "wrong_request", "unknown_version", "other_revision", "no_provider"):
            def control(req):
                if "CatalogueRequest" not in req.get("message", {}):
                    return self.control(req)
                page = live_page(self.offered, self.app)
                response = page["message"]["CatalogueResponse"]
                listing = response["result"]["Ok"]
                if "cursor" not in req["message"]["CatalogueRequest"]["query"]:
                    listing.update(rows=[], exhausted=False, next_cursor=[1])
                elif change == "wrong_peer":
                    listing["providers"][0]["provider"] = "23"
                elif change == "wrong_request":
                    response["correlation"] += 1
                elif change == "unknown_version":
                    page["version"] += 1
                elif change == "other_revision":
                    listing["revision"] = "unrelated"
                else:
                    del listing["providers"]
                return page
            with self.subTest(change=change), patch.object(self.session, "control", side_effect=control):
                with self.assertRaises(walk.Failed):
                    self.driver.op(self.command)
        self.assertEqual(self.calls, [])

    def test_a_replacement_provider_with_a_consistent_new_catalogue_is_still_foreign(self):
        self.driver.op_files_here(self.folder)
        self.peer = "21"
        for row in self.offered:
            row["provider"] = self.peer
        with self.assertRaises(walk.Failed):
            self.driver.op(self.command)
        self.assertEqual(len(self.calls), 1)

    def test_workspace_switch_between_catalogue_and_call_dispatches_nothing(self):
        def switch(request):
            result = self.control(request)
            self.session.state_dump.return_value = wire_state(self.window, workspace=OTHER_WORKSPACE)
            return result
        self.session.control.side_effect = switch
        with self.assertRaises(walk.Failed):
            self.driver.op(self.command)
        self.assertEqual(self.calls, [])

    def test_folder_menu_hits_one_clipped_row_among_repeated_actions(self):
        spec, = [op for op in self.ops["rename"] if "files_row" in op]
        self.folder = ""
        go = self.root + "\x1fgo"
        action = live_action(self.app, self.root, "go", ["place"])
        action["action"]["params"].append({"name": "carrying", "ty": "boolean"})
        self.offered.append(action)
        self.session.targets.return_value = [
            {"name": name, "identity": identity, "rect": bounds, "shown": bounds, "pressable": True,
             "role": "ListItem" if identity == go else "List",
             "actions": ["activate", "show-context-menu"] if identity == go else ["activate"],
             "level": None, "selected": False}
            for name, identity, bounds in [
                ("Files", self.root + "\x1ftouch_entry", [280, 108, 700, 606]),
                ("Other", go, [280, 108, 684, 36]),
                ("Projects", go, [280, 144, 684, 36])]]
        presses = []
        def control(req):
            if req.get("op") != "click_window_at":
                return self.control(req)
            presses.append(req)
            return {"ok": {}}
        self.session.control.side_effect = control
        self.driver.op(spec)
        press, = presses
        self.assertEqual((press["op"], press["button"], press["x"], press["y"]),
                         ("click_window_at", "right", 622, 162))
        self.assertEqual(press["client"]["workspace"], WORKSPACE)
        self.assertEqual(press["target"], 2)
        self.session.click_at.assert_not_called()
        self.session.click_named.assert_not_called()
        self.session.click_doing.assert_not_called()

    def test_clipboard_and_selection_formats_cannot_be_interchanged(self):
        ops = self.ops["copy-paste"]
        idx = ops.index(self.command)
        for action, reply, offset in [("selected_entries", "[]", -2),
                                      ("clipboard_status", {"paths": ["walk.png"], "cut": False}, -1),
                                      ("clipboard_status", '{"paths":["other"],"cut":false}', -1)]:
            self.responses[action] = reply
            with self.subTest(action=action), self.assertRaises(walk.Failed):
                self.driver.op(ops[idx+offset])

    def test_duplicated_root_foreign_peer_and_wrong_parameters_never_dispatch(self):
        row = self.offered[-1]
        other = self.offered[:-1]
        for rows in [other, self.offered + [row], other + [dict(row, provider="8")],
                     self.offered + [live_action(self.app, "tl:" + self.app + ":root-other",
                                                 "key_on", ["focused", "key"])],
                     other + [dict(row, resource={"id": "other"})],
                     other + [live_action(self.app, self.root, "key_on", ["key", "else"])]]:
            self.offered = rows
            with self.assertRaises(walk.Failed):
                self.driver.op(self.command)
        self.assertTrue(all(c["target"]["address"]["action"] == "read" for c in self.calls))

    def test_no_command_after_window_provider_workspace_or_folder_changes(self):
        from unittest.mock import patch
        self.driver.op_files_here(self.folder)
        for change in ({"active": False}, {"tab": 9}, {"window": 19}, {"resource": "other"}):
            with patch.dict(self.window, change), self.assertRaises(walk.Failed):
                self.driver.op(self.command)
        with patch.object(self.session.windows, "return_value", [self.window, dict(self.window, tab=6)]):
            with self.assertRaises(walk.Failed):
                self.driver.op(self.command)
        for field, value in (("peer", "99"), ("folder", "Other")):
            with patch.object(self, field, value), self.assertRaises(walk.Failed):
                self.driver.op(self.command)
        with patch.object(walk, "held_workspace", return_value="away"), self.assertRaises(walk.Failed):
            self.driver.op(self.command)
        self.assertTrue(all(c["target"]["address"]["action"] == "read" for c in self.calls))

    def test_wrong_receipt_or_unconfirmed_update_fails_without_retry(self):
        for changed in ({"invocation": "another"}, {"status": {"Cancelled": {}}},
                        {"status": {"Failed": {}}}, {"status": "Accepted"}):
            self.calls.clear()
            def reply(req):
                response = self.control(req)
                if self.calls and self.calls[-1]["target"]["address"]["action"] == "key_on":
                    response["message"]["Receipt"].update(changed)
                return response
            self.session.control.side_effect = reply
            with self.assertRaises(walk.Failed):
                self.driver.op(self.command)
            self.assertEqual(len(self.calls), 2)

    def test_each_fixture_opens_once_and_still_checks_the_destination(self):
        opened = []
        for ops in self.ops.values():
            for i, op in enumerate(ops):
                row = op.get("files_row", {})
                if "opens" in row:
                    opened.append(row["path"])
                    self.assertIn({"wait_window": row["opens"]}, ops[i+1:])
                    self.assertNotEqual(ops[i+1], {"key": "Enter"})
        self.assertEqual(len(set(opened)), 10)
        self.driver.files_instance = (1, 5, WORKSPACE, self.peer)
        self.driver.opening_file = "so.tilo.sheets"
        self.session.windows.return_value = [self.window, {"app_id": "so.tilo.pdf-viewer",
                                                           "window": 9, "tab": 19, "active": True}]
        with self.assertRaises(walk.Failed):
            self.driver.op_wait_window(self.driver.opening_file)
        self.session.click_at.assert_not_called()


class FilesControls(unittest.TestCase):
    def test_view_options_and_both_layouts_use_only_drawn_files_controls(self):
        from unittest.mock import Mock
        spec = walk.load_walk("files")[1]
        app = spec["tl"]["id"]
        actions = [op for step in spec["steps"] for op in step["ops"] if "files_view" in op]
        self.assertEqual([op["files_view"] for op in actions], ["Paste", "Grid", "List"])
        session = Mock()
        window = wire_window(app, tab=8)
        window["rect"] = [100, 0, 800, 600]
        window["surface"]["geometry"] = [100, 0, 800, 600]
        window["surface"]["buffer"]["size"] = [800, 600]
        session.state_dump.return_value = wire_state(window)
        session.windows.return_value = [window]
        driver = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"), session=session)

        def target(name, x, **extra):
            return {"name": name, "shown": [x, 20, 20, 20], "pressable": True, **extra}

        more = target("More actions", 110, identity="nav-more-open:content")
        view = target("View options", 150)
        grid, rows = target("Grid", 200), target("List", 230)
        menu = [target("Sort by name", 300), target("Paste", 350), grid, rows]

        def exercise(frames, clicks):
            session.reset_mock()
            # A different window's button, the sidebar's overflow and a
            # closed menu all advertise names the walk must not press.
            other = [target("View options", 0), dict(more, identity="nav-more-open:sidebar"),
                     dict(view, shown=None), dict(menu[1], shown=None)]
            session.targets.side_effect = lambda **kw: other + frames[0]
            session.click_at.side_effect = lambda x, y: (frames.pop(0), {"ok": {}})[1]
            for op in actions:
                driver.op(op)
            self.assertEqual([c.args[0] for c in session.click_at.call_args_list], clicks)

        exercise([[view, grid, rows], menu, [grid, rows], [dict(grid, selected=True), rows],
                  [grid, dict(rows, selected=True)]], [160, 360, 210, 240])
        exercise([[more], [view], menu] * 3 + [[more]],
                 [120, 160, 360, 120, 160, 210, 120, 160, 240])
        session.reset_mock()
        frames = [[view], [*menu, target("Paste", 400)]]
        session.targets.side_effect = lambda **kw: frames[0]
        session.click_at.side_effect = lambda x, y: (frames.pop(0), {"ok": {}})[1]
        with self.assertRaisesRegex(walk.Failed, "ambiguous Files control"):
            driver.op(actions[0])
        session.click_at.assert_called_once_with(160, 30)
        window["active"] = False
        session.reset_mock()
        with self.assertRaises(walk.Failed):
            driver.op(actions[0])
        session.click_at.assert_not_called()

    def test_copy_cannot_be_a_move_a_stale_file_or_a_different_picture(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            state = Path(folder)
            driver = walk.Walk(walk.load_walk("files")[1], "tl", state, state)
            dest = state / "home/Archive"
            dest.mkdir(parents=True)
            original = dest.parent / "walk.png"
            original.write_bytes(walk.picture_named(original.name))
            copy = dest / original.name
            check = {"name": original.name, "folder": "Archive"}
            driver.op_image_copy(dict(check, before=True))
            copy.write_bytes(original.read_bytes())
            driver.op_image_copy(check)
            with self.assertRaises(walk.Failed):
                driver.op_image_copy(dict(check, before=True))
            copy.write_bytes(walk.picture_named("other.png"))
            with self.assertRaises(walk.Failed):
                driver.op_image_copy(check)
            original.replace(copy)
            with self.assertRaises(walk.Failed):
                driver.op_image_copy(check)


class FilesPackage(unittest.TestCase):
    """A synthetic inspector and a separate Store read. No signer or install here."""

    def setUp(self):
        from unittest.mock import Mock, patch
        spec = walk.load_walk("files")[1]
        self.ops = {step["id"]: step["ops"] for step in spec["steps"]}
        self.review = self.ops["package"][-1]
        self.press, = [op for op in self.ops["package-install"] if "press_reviewed" in op]
        session = self.session = Mock(account=None, state=Path("/nonexistent"))
        store = "so.tilo.store"
        window = wire_window(store, tab=2, title="App Store")
        window["rect"] = [0, 0, 800, 600]
        window["surface"]["geometry"] = [0, 0, 800, 600]
        window["surface"]["buffer"]["size"] = [800, 600]
        session.windows.return_value = [window]
        session.state_dump.return_value = wire_state(window)
        resource = "tl:so.tilo.store:root-r4polcvt"
        session.actions.return_value = [
            live_action(store, resource, verb) for verb in ("read", "import_package", "install_reviewed")]
        self.reads = Mock()
        def control(req):
            if "op" in req:
                return client_control(session, req)
            if "CatalogueRequest" in req["message"]:
                return live_page(session.actions.return_value, store)
            call = req["message"]["Invoke"]
            return walk.real_apps.frame({"Receipt": {"invocation": call["invocation"],
                                                      "status": self.reads(call)}})
        session.control.side_effect = control
        session.guarded.return_value = {"ok": {}}
        self.driver = walk.Walk(spec, "tl", session.state, session.state, session=session)
        self.driver.step_on = None
        signer = "1234567890abcdef" * 4
        root = "ab" * 32
        self.driver.packages["walk.tapp"] = (WORKSPACE, root, signer, 512)
        self.driver.files_instance = (3, 5, WORKSPACE, "8")
        self.driver.file_handler = (store, 1, 2, WORKSPACE)
        self.inspect = self.enterContext(patch.object(walk, "run"))
        self.inspect.return_value = (f"package-id: tapp:{root}\narchive-size: 512 bytes\nform: full\n"
                                     f"publisher-identity: ed25519:{signer}\nsignature: valid\n"
                                     "--- manifest.toml ---\n")
        self.app = {"identity": "so.tilo.lang.counter", "publisher": signer,
                    "key": "1234 5678 90ab cdef", "trust": "unverified", "installed": ""}
        self.fields = {"reviewed_app": self.app["identity"], "reviewed_root": root,
                       "reviewed_file": {"file": {"name": "walk.tapp", "size": 512}},
                       "apps": {"count": 1, "items": [{"fields": self.app}]}}
        value = {"item": resource, "fields": self.fields}
        self.reads.return_value = {"Completed": {"output": {"value": value}}}
        self.targets = session.targets.return_value = [
            {"name": name, "shown": [10, 10, 50, 20], "rect": [10, 10, 50, 20],
             "role": "Label", "actions": [], "pressable": False}
            for name in ["Counter", "Unverified publisher",
                         "Signed with key 1234 5678 90ab cdef. Install it only if you know who made it.",
                         "Install reviewed package"]]
        self.targets[-1].update(identity=resource + "\x1finstall_reviewed", pressable=True,
                                role="Button", actions=["activate"])

    def reviewed(self):
        found = self.driver.op(self.review)
        self.driver.steps.append({"id": "package", "ops": [{**self.review, "found": found}]})
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_only_the_reviewed_file_is_pressed_once_after_two_reads(self):
        self.reviewed()
        result = self.driver.op(self.press)
        self.session.guarded.assert_called_once_with(35, 20, "left")
        press, = [c.args[0] for c in self.session.control.call_args_list
                  if c.args[0].get("op") == "click_window_at"]
        self.assertEqual((press["target"], press["client"]["workspace"]), (3, WORKSPACE))
        self.assertEqual(self.reads.call_count, 2)
        for call in self.reads.call_args_list:
            self.assertEqual(call.args[0]["target"], {"provider": "12", "address": {
                "resource": "tl:so.tilo.store:root-r4polcvt", "action": "read"}})
        self.assertEqual(self.reads.call_args.args[0]["argument"]["Json"],
                         {"field": "apps", "where": {"identity": "so.tilo.lang.counter"}})
        self.driver.steps.append({"id": "package-install", "ops": [{**self.press, "found": result}]})
        self.session.click_doing.assert_not_called()
        self.session.click_named.assert_not_called()
        for name in ("package-records", "package-settings"):
            self.driver.op(self.ops[name][0])
        self.session.state_dump.return_value = {"workspace_tree": {"active": "away"},
                                                "held_workspaces": [{"workspace": "away"}]}
        for name in ("package-records", "package-settings"):
            with self.assertRaisesRegex(walk.Failed, "workspace"):
                self.driver.op(self.ops[name][0])

    def test_post_install_read_stays_with_the_reviewed_window_and_peer(self):
        from unittest.mock import patch
        self.reviewed()
        self.driver.op(self.press)
        read, = [op for op in self.ops["package-install"] if "read" in op]
        self.fields.update(reviewed_app="", reviewed_root="")
        self.driver.op(read)
        self.assertEqual(self.reads.call_count, 3)
        with patch.object(self.driver, "file_handler", None), self.assertRaises(walk.Failed):
            self.driver.op(read)
        store = "so.tilo.store"
        rows = [dict(row, provider="30") for row in self.session.actions.return_value]
        self.session.control.side_effect = lambda req: live_page(rows, store, peer="30")
        with self.assertRaisesRegex(walk.Failed, "provider changed"):
            self.driver.op(read)
        self.assertEqual(self.reads.call_count, 3)
        self.session.guarded.assert_called_once()

    def test_store_aliases_are_never_the_document_that_authorizes_install(self):
        store = "so.tilo.store"
        rows = self.session.actions.return_value
        rows[:0] = [live_action(store, "tl:" + store, op)
                    for op in ("read", "import_package", "install_reviewed")]
        self.reviewed()
        self.assertEqual(self.reads.call_args.args[0]["target"]["address"],
                         {"resource": "tl:so.tilo.store:root-r4polcvt", "action": "read"})
        rows[-1]["provider"] = "23"
        with self.assertRaises(walk.Failed):
            self.driver.op(self.press)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_only_one_store_root_with_its_own_read_and_install_can_be_reviewed(self):
        rows = self.session.actions.return_value
        for row in rows:
            for changed in [rows + [row], [r for r in rows if r is not row],
                            [dict(r, app_id="other") if r is row else r for r in rows]]:
                self.session.actions.return_value = changed
                with self.assertRaises(walk.Failed):
                    self.driver.op(self.review)
        self.reads.assert_not_called()
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_install_rechecks_the_actual_control_and_window_after_the_workspace(self):
        from unittest.mock import patch
        self.reviewed()
        button = self.targets[-1]
        other = "tl:other:root-r4polcvt\x1finstall_reviewed"
        for change in [dict(identity=other), dict(identity=None),
                       dict(identity="tl:so.tilo.store:root-r4polcvt\x1f7cabzl2m"),
                       dict(identity="tl:so.tilo.store:root-other\x1finstall_reviewed"),
                       dict(pressable=False), dict(shown=None), dict(shown=[50, 10, 50, 20])]:
            changed = [*self.targets[:-1], dict(button, **change)]
            with self.subTest(change=change), patch.object(
                    self.session, "targets", side_effect=[self.targets, changed]):
                with self.assertRaises(walk.Failed):
                    self.driver.op(self.press)
        for overlay in [dict(button, identity=other), dict(button, name="Other", identity=other)]:
            with patch.object(self.session, "targets", return_value=[overlay, *self.targets]):
                with self.assertRaises(walk.Failed):
                    self.driver.op(self.press)
        window, = self.session.windows.return_value
        for change in [dict(active=False), dict(window=2), dict(tab=3), dict(rect=[0, 0, 700, 600])]:
            with patch.object(self.session, "windows",
                              side_effect=[[window], [window], [dict(window, **change)]]):
                with self.assertRaises(walk.Failed):
                    self.driver.op(self.press)
        here = self.session.state_dump.return_value
        self.session.state_dump.side_effect = [here, here, {}]
        with self.assertRaisesRegex(walk.Failed, "workspace"):
            self.driver.op(self.press)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_a_client_cannot_pose_as_the_shell_frame_around_install(self):
        window, = self.session.windows.return_value
        area = window["rect"]
        self.assertEqual(window["surface"]["geometry"], area)
        frame = {"name": "App Store", "rect": area, "shown": area, "pressable": True,
                 "role": "Window", "actions": ["activate"],
                 "identity": "tl:so.tilo.shell:root-oomdh5mi\x1fstrip\x1fbring_forward"}
        self.reviewed()
        for other in (frame, dict(frame, name="Other"), dict(frame, shown=[0, 0, 400, 200]),
                      dict(frame, identity="tl:other:root-a\x1fstrip\x1fbring_forward")):
            self.targets.append(other)
            with self.assertRaises(walk.Failed):
                self.driver.op(self.press)
            self.targets.pop()
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_review_rejects_a_foreign_receipt_even_if_the_payload_matches(self):
        control = self.session.control.side_effect
        def wrong(request):
            reply = control(request)
            if "Receipt" in reply["message"]:
                reply["message"]["Receipt"]["invocation"] = "elsewhere"
            return reply
        self.session.control.side_effect = wrong
        with self.assertRaisesRegex(walk.Failed, "no unambiguous result"):
            self.driver.op(self.review)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_a_store_title_does_not_establish_workspace_ownership(self):
        self.reviewed()
        state = self.session.state_dump.return_value
        ws, = state["workspace_tree"]["workspaces"]
        other = dict(ws, id=OTHER_WORKSPACE)
        ws["strips"] = []
        state["workspace_tree"]["workspaces"].append(other)
        state["held_workspaces"].append({"workspace": OTHER_WORKSPACE})
        with self.assertRaises(walk.Failed):
            self.driver.op(self.press)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_store_review_must_be_the_handler_that_opened_the_file(self):
        self.reviewed()
        self.driver.file_handler = ("so.tilo.store", 1, 4, WORKSPACE)
        with self.assertRaises(walk.Failed):
            self.driver.op(self.press)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()

    def test_install_never_retries_an_uncertain_press(self):
        self.reviewed()
        self.session.guarded.return_value = {"ok": {}, "error": "lost"}
        with self.assertRaisesRegex(walk.Failed, "acknowledged"):
            self.driver.op(self.press)
        with self.assertRaisesRegex(walk.Failed, "already pressed"):
            self.driver.op(self.press)
        self.session.guarded.assert_called_once_with(35, 20, "left")

    def test_a_ready_store_does_not_replace_a_successful_step(self):
        self.reviewed()
        prior, = self.driver.steps
        for records in [[], [dict(prior, failed="late failure")], [prior, prior],
                        [dict(prior, ops=[])], [dict(prior, ops=prior["ops"] * 2)]]:
            self.driver.steps = records
            with self.assertRaises(walk.Failed):
                self.driver.op(self.press)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()
        for records in [[], [{"id": "package-install", "ops": []}],
                        [{"id": "package-install", "failed": "no receipt"}]]:
            self.driver.steps = records
            for name in ["package-records", "package-settings"]:
                with self.assertRaises(walk.Failed):
                    self.driver.op(self.ops[name][0])

    def test_a_substitution_even_with_the_same_short_key_stops_the_press(self):
        from unittest.mock import patch
        self.reviewed()
        for record, field, wrong in [
                (self.fields, "reviewed_root", "cd" * 32),
                (self.fields, "reviewed_app", "another"),
                (self.fields["reviewed_file"]["file"], "name", "other.tapp"),
                (self.fields["apps"], "count", 2),
                (self.app, "identity", "other"), (self.app, "trust", "attestor"),
                (self.app, "publisher", self.app["publisher"][:-1] + "0"),
                (self.targets[2], "name", "Signed with key another"),
                (self.targets[3], "pressable", False)]:
            with self.subTest(field=field), patch.dict(record, {field: wrong}):
                with self.assertRaises(walk.Failed):
                    self.driver.op(self.press)
        reading = self.reads.return_value
        for reply in [{"Failed": "private file reference"}, dict(reading, Failed={})]:
            with patch.object(self, "reads", return_value=reply):
                with self.assertRaisesRegex(walk.Failed, "no unambiguous result") as failure:
                    self.driver.op(self.press)
                self.assertNotIn("private file reference", str(failure.exception))
        header = self.inspect.return_value
        for field in ["signature: valid", "form: full", "ab" * 32, self.app["publisher"]]:
            self.inspect.return_value = header.replace(field, "cd" * 32) + field + "\n"
            with self.assertRaises(walk.Failed):
                self.driver.op(self.press)
        self.session.click_at.assert_not_called()
        self.session.guarded.assert_not_called()


class TheAskAStepAnswers(unittest.TestCase):
    """An `answer` takes the call this step's press raised — the one that started after the step
    began — never one a step before it left waiting, which is what answered the internet ask
    instead of the delete's."""

    OLDER = {"id": "older", "status": "waiting", "started_ms": 1_000,
             "asked": {"words": "Calendar wants to use the internet", "files": None}}
    OWN = {"id": "own", "status": "waiting", "started_ms": 5_000,
           "asked": {"words": "Delete event?", "files": None}}
    CHOOSER = {"id": "file", "status": "waiting", "started_ms": 5_100, "asked": {"files": {}}}
    ENDED = {"id": "done", "status": "ended", "started_ms": 5_200, "asked": {"files": None}}

    def test_the_steps_own_ask_is_the_one_picked(self):
        rows = [self.OLDER, self.OWN, self.CHOOSER, self.ENDED]
        self.assertEqual([q["id"] for q in walk.asks_since_start(rows, 4_000)], ["own"])

    def test_an_ask_that_waited_before_the_step_is_not_picked(self):
        self.assertEqual(walk.asks_since_start([self.OLDER], 4_000), [])

    def test_two_asks_raised_in_the_step_are_both_named_never_one_guessed(self):
        twin = dict(self.OWN, id="twin", started_ms=5_001)
        self.assertEqual([q["id"] for q in walk.asks_since_start([self.OWN, twin], 4_000)],
                         ["own", "twin"])


class AnsweringCalls(unittest.TestCase):
    """Drive the walk through the session's normal read and resolve frames."""

    NETWORK = {"app": "so.tilo.music", "action": "session.asks#answer",
               "words": "Music wants to use the internet", "resolution": "approve"}
    PLAY = {"app": "so.tilo.music", "action": "so.tilo.music#play_song", "resolution": "approve"}

    def setUp(self):
        from unittest.mock import patch
        self.enterContext(patch.object(walk, "session_person", return_value="local"))
        self.network = self.call("network", "session.asks#answer",
                                 {"program": {"app_id": "so.tilo.music"}},
                                 words="Music wants to use the internet")
        self.play = self.call("play", "so.tilo.music#play_song",
                              {"app": {"app": "so.tilo.music"}}, verb="Play song")
        self.session = self.Session()
        self.driver = walk.Walk({"tl": {"id": "so.tilo.file-explorer"}}, "tl",
                                Path("/nonexistent"), Path("/nonexistent"), session=self.session)
        self.driver.step_epoch = 4
        self.driver.unmade = {}

    @staticmethod
    def call(ident, action, by, **facts):
        return {"id": ident, "status": "waiting", "started_ms": 5000, "person": "local",
                "by": {"kind": "person", "id": "local"}, "action": action, "asked": {
            "askedAtMs": 5000, "takes": [], "choices": [], "app": action.split("#")[0], "action": action, "by": by, "workspace": "here",
            "record": {"record": ident, "workspace": "here"}, "words": "", "verb": "", "files": None,
            "offers": ["approve", "decline"], "answeredBy": None, **facts}}

    class Session(walk.Session):
        def __init__(self):
            super().__init__(Path("/nonexistent"))
            self.rows = []
            self.after = []
            self.calls = []
            self.shots = []
            self.status = {"Completed": {"output": {}}}
            self.pages = 0

        def snapshot(self, path):
            self.shots.append(path.name)

        def control(self, request, timeout=30):
            if request.get("op") == "state_dump":
                return {"state": {"workspace_tree": {"active": "here"},
                                  "held_workspaces": [{"workspace": "here"}]}}
            if request.get("op") in ("windows", "settings"):
                return {"answer": {"windows": []}}
            if request.get("op") == "list_targets":
                return {"targets": [{"name": "walk", "rect": [0, 0, 10, 10]}]}
            message = request["message"]
            if "ResourceRead" in message:
                assert message["ResourceRead"]["read"] == {
                    "workspace": "here", "app": "tilo.invocations", "record": ""}
                result = {"Ok": json.dumps({"records": [{"value": {"items": self.rows}}]})}
                if self.rows == "denied":
                    result = {"Err": "NotPermitted"}
                return walk.real_apps.frame({"ResourceReading": {"result": result}})
            if "CatalogueRequest" in message:
                self.pages += 1
                page = {"revision": str(self.pages // 22), "next_cursor": [self.pages % 22],
                        "stale_cursor": self.pages % 22 == 0}
                return walk.real_apps.frame({"CatalogueResponse": {"result": {"Ok": page}}})
            call = message["Invoke"]
            assert call["target"]["provider"] == "tilo.invocations"
            self.calls.append((call["target"]["address"], call["argument"]["Json"]))
            self.rows = self.after.pop(0)
            return walk.real_apps.frame({"Receipt": {"invocation": call["invocation"],
                                                     "status": self.status}})

    def music_step(self, any_order=False):
        from unittest.mock import patch
        clock = iter([4])
        with patch.object(walk.time, "time", side_effect=lambda: next(clock, 6)), patch.object(
                walk, "patience_cut_by", None), patch.dict(walk.never_came), patch.dict(
                walk.real_apps.LISTED):
            return self.driver.step(7, {
                "id": "music", "said": "Play a song", "answers_in_any_order": any_order,
                "ops": [{"answer": self.NETWORK}, {"answer": self.PLAY}, {"must": ["walk"]}]})

    def test_opening_a_workspace_song_needs_only_musics_network_question(self):
        spec = walk.load_walk("files")[1]
        step, = [s for s in spec["steps"] if s["id"] == "music"]
        self.assertFalse(step.get("answers_in_any_order"))
        self.assertEqual([op["answer"] for op in step["ops"] if "answer" in op], [self.NETWORK])

    def test_only_the_two_explicit_music_questions_can_be_taken_together(self):
        self.session.rows = [self.play, self.network]
        self.session.after = [[self.play], []]
        result = self.music_step(any_order=True)
        self.assertNotIn("failed", result)
        self.assertEqual([a["resource"] for a, _ in self.session.calls], ["here/network", "here/play"])

    def test_network_arriving_during_the_play_shot_preserves_the_pinned_id(self):
        snapshot = self.session.snapshot
        def during(path):
            snapshot(path)
            if len(self.session.shots) == 1:
                self.session.rows.append(self.network)
        self.session.snapshot = during
        self.session.rows = [self.play]
        self.session.after = [[self.network], []]
        result = self.music_step(any_order=True)
        self.assertNotIn("failed", result)
        self.assertEqual([op["answer"] for op in result["ops"][:2]], [self.PLAY, self.NETWORK])
        self.assertEqual([a["resource"] for a, _ in self.session.calls], ["here/play", "here/network"])

    def test_duplicate_unrelated_or_stale_questions_prevent_either_answer(self):
        duplicate = self.call("second", self.PLAY["action"], self.play["asked"]["by"])
        for extra in [duplicate, dict(duplicate, started_ms=2),
                      self.call("other", "so.tilo.music#delete", self.play["asked"]["by"]),
                      dict(duplicate, asked=dict(duplicate["asked"], workspace="other"))]:
            self.session.rows = [self.network, self.play, extra]
            self.assertIn("failed", self.music_step(any_order=True))
            self.assertEqual(self.session.calls, [])

    def test_a_question_before_the_row_press_is_stale_even_in_the_same_step(self):
        self.driver.opening_file = self.PLAY["app"]
        self.driver.files_instance = (1, 5, "here", "12")
        self.driver.file_press = 5.1
        self.driver.pending_answers = {self.PLAY["action"]: self.PLAY}
        self.driver.pinned_questions = {}
        self.session.rows = [self.play]
        with self.assertRaisesRegex(walk.Failed, "earlier question"):
            self.driver.op_answer(self.PLAY)
        self.assertEqual(self.session.calls, [])

    def test_replacing_a_pinned_second_request_stops_after_the_first_receipt(self):
        self.session.rows = [self.network, self.play]
        self.session.after = [[self.call("new", self.PLAY["action"], self.play["asked"]["by"])]]
        self.assertIn("failed", self.music_step(any_order=True))
        self.assertEqual([a["resource"] for a, _ in self.session.calls], ["here/network"])

    def test_the_next_call_can_already_be_waiting_when_the_first_answer_is_taken(self):
        self.session.rows = [self.network]
        self.session.after = [[self.play], [{"id": "play", "status": "running"}]]
        result = self.music_step()
        self.assertNotIn("failed", result)
        self.assertEqual(self.session.calls, [
            ({"resource": f"here/{name}", "action": "resolve"}, {"resolution": "approve"})
            for name in ("network", "play")])
        self.assertEqual([op["found"]["question"] for op in result["ops"][:2]], ["network", "play"])
        self.assertEqual(self.session.shots, ["07-music-asked.png", "07-music-asked-2.png",
                                              "07-music.png"])
        self.assertEqual(self.session.pages, 0)

    def test_after_a_refused_read_a_new_step_can_wait_for_its_first_question(self):
        self.session.rows = "denied"
        self.assertIn("not_permitted", self.music_step()["failed"])
        self.assertEqual(self.session.calls, [])
        self.session.rows, self.session.after = [], [[self.play], []]
        control = self.session.control

        def first_read_empty(request, timeout=30):
            response = control(request, timeout)
            if "ResourceRead" in request.get("message", {}):
                self.session.control = control
                self.session.rows = [self.network]
            return response

        self.session.control = first_read_empty
        result = self.music_step()
        self.assertNotIn("failed", result)
        self.assertEqual([op["found"]["question"] for op in result["ops"][:2]], ["network", "play"])

    def test_a_third_question_fails_the_step_before_the_diagnostic_listing_runs_out(self):
        self.session.rows = [self.network]
        self.session.after = [[self.play], [self.network]]
        result = self.music_step()
        self.assertEqual(len(self.session.calls), 2)
        self.assertEqual(len([shot for shot in result["shots_held"] if shot.get("path")]), 2)
        self.assertTrue(result["failed"].startswith("questions still waiting"), result)
        self.assertIn("its offered actions are unread", result["failed"])
        self.assertIn("ran past 256 pages: restarted 11 times", result["failed"])
        self.assertNotIn("actions", result)

    def test_wrong_requester_action_words_or_duplicate_never_resolves(self):
        def changed(row, **changes):
            return dict(row, asked={**row["asked"], **changes})

        for expected, rows in [
                (self.NETWORK, [self.play]), (self.PLAY, [self.network]),
                (self.NETWORK, [changed(self.network, words="Music wants the microphone")]),
                (self.NETWORK, [changed(self.network, by={"program": {"app_id": "other"}})]),
                (self.NETWORK, [changed(self.network, by={"program": {"appId": "so.tilo.music"}})]),
                (self.PLAY, [changed(self.play, by={"app": {"app": "other"}})]),
                (self.PLAY, [changed(self.play, by={"app": "so.tilo.music"})]),
                (self.PLAY, [changed(self.play, by={"agent": {}, **self.play["asked"]["by"]})]),
                (self.PLAY, [changed(self.play, action="so.tilo.music#remove")]),
                (self.PLAY, [changed(self.play, app="so.tilo.contacts")]),
                (self.NETWORK, [dict(self.network, action="so.tilo.shell#open")]),
                (self.NETWORK, [dict(self.network, action="so.tilo.browser#answer")]),
                (self.NETWORK, [dict(changed(self.network, action="so.tilo.shell#answer"),
                                     action="so.tilo.shell#answer")]),
                (self.NETWORK, [dict(self.network, action="app.camera:here:so.tilo.music#answer")]),
                (self.NETWORK, [changed(self.network, app="so.tilo.music")]),
                (self.PLAY, [dict(self.play, person="someone else")]),
                (self.PLAY, [dict(self.play, by={"kind": "person", "id": "other"})]),
                (self.PLAY, [dict(self.play, action="so.tilo.music#delete")]),
                (self.PLAY, [dict(self.play, started_ms="5000")]),
                (self.PLAY, [changed(self.play, askedAtMs=3999)]),
                (self.PLAY, [self.play, dict(self.play, status="ended")]),
                (self.PLAY, [changed(self.play, verb=42)]),
                (self.PLAY, [changed(self.play, choices=["one"])]),
                (self.PLAY, [changed(self.play, takes=[{}])]),
                (self.PLAY, [changed(self.play, offers=["decline"])]),
                (self.PLAY, [changed(self.play, answeredBy="other/form#submit")]),
                (self.PLAY, [changed(self.play, record={"workspace": "here", "record": "other"})]),
                (self.PLAY, [changed(self.play, record={"workspace": "away", "record": "play"})]),
                (self.PLAY, [changed(self.play, workspace="elsewhere")]),
                (self.PLAY, [self.play, self.play]), (self.PLAY, [self.network, self.play]),
                ("approve", [self.play])]:
            with self.subTest(expected=expected, rows=rows):
                self.session.rows = rows
                with self.assertRaises(walk.Failed):
                    self.driver.op_answer(expected)
                self.assertEqual(self.session.calls, [])

    def test_a_changed_question_is_not_answered_after_its_shot(self):
        self.session.rows = [self.play]
        self.session.snapshot = lambda path: self.session.rows.clear()
        with self.assertRaisesRegex(walk.Failed, "changed before"):
            self.driver.op_answer(self.PLAY)
        self.assertEqual(self.session.calls, [])

    def test_even_the_walks_own_app_needs_an_exact_action(self):
        self.driver.v["id"] = "so.tilo.music"
        self.session.rows = [self.play]
        self.session.after = [[]]
        for value in ("approve", {"resolution": "approve"}, {"action": "so.tilo.music#remove"}):
            with self.assertRaises(walk.Failed):
                self.driver.op_answer(value)
        self.assertEqual(self.session.calls, [])
        answer = self.driver.op_answer({"action": "so.tilo.music#play_song"})
        self.assertEqual(answer["question"], "play")

    def test_favoriting_a_contact_inspects_questions_without_answering_them(self):
        spec = walk.load_walk("contacts")[1]
        step = next(step for step in spec["steps"] if step["id"] == "favorite")
        ops = [(op, v) for variant, op, v in ops_of(step) if variant in (None, "tl")]
        self.assertNotIn("answer", [op for op, _ in ops])
        inspect, = (v for op, v in ops if op == "questions")
        app = spec["tl"]["id"]
        driver = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"),
                           session=self.session)
        driver.step_epoch, driver.step_on = 4, None
        self.assertEqual(driver.op({"questions": inspect})["questions"], [])
        self.session.rows = [self.call("priority", f"{app}#publish_priority",
                                       {"app": {"app": app}}), self.play]
        pending = driver.op({"questions": inspect})["questions"]
        self.assertEqual({row["handle"] for row in pending}, {"priority", "play"})
        self.assertEqual(self.session.calls, [])

    def test_the_walks_answer_only_the_action_their_press_asks_about(self):
        for name, step_id, verb in [
                ("calendar", "delete", "remove"), ("tasks", "delete", "remove"),
                ("contacts", "merge-duplicate", "merge_into"),
                ("video-player", "recent", "clear_recent")]:
            with self.subTest(walk=name, step=step_id):
                spec = walk.load_walk(name)[1]
                app = spec["tl"]["id"]
                source = walk.package_dir(spec["tl"]["package"]) / "app.tl"
                self.assertRegex(source.read_text(), rf"\baction {verb}\(")
                step = next(step for step in spec["steps"] if step["id"] == step_id)
                value, = (v for variant, op, v in ops_of(step)
                          if variant in (None, "tl") and op == "answer")
                session = self.Session()
                driver = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"),
                                   session=session)
                driver.step_epoch, driver.step_on = 4, None
                by = {"app": {"app": app, "title": spec["said"], "author": None}}
                session.rows = [self.call("other", f"{app}#delete", by)]
                with self.assertRaises(walk.Failed):
                    driver.op({"answer": value})
                self.assertEqual(session.calls, [])
                session.rows = [self.call("right", f"{app}#{verb}", by)]
                session.after = [[{"id": "right", "status": "ended"}]]
                self.assertEqual(driver.op({"answer": value})["question"], "right")
                self.assertEqual(session.calls, [
                    ({"resource": "here/right", "action": "resolve"}, {"resolution": "approve"})])

    def test_a_different_receipt_cannot_prove_the_answer_even_if_the_record_is_gone(self):
        control = self.session.control

        def other_receipt(request, timeout=30):
            response = control(request, timeout)
            if "Invoke" in request.get("message", {}):
                response["message"]["Receipt"]["invocation"] = "another"
            return response

        self.session.control = other_receipt
        self.session.rows, self.session.after = [self.play], [[]]
        with self.assertRaisesRegex(walk.Failed, "different resolve"):
            self.driver.op_answer(self.PLAY)
        self.assertFalse(self.driver.answered)

    def test_an_older_question_and_an_answered_id_are_never_picked_up(self):
        self.session.rows = [dict(self.play, started_ms=4000), self.network]
        self.session.after = [[]]
        self.driver.op_answer(self.NETWORK)
        self.session.rows = [self.network]
        with self.assertRaisesRegex(walk.Failed, "already answered"):
            self.driver.op_answer(self.NETWORK)
        self.assertEqual(len(self.session.calls), 1)

    def test_a_refusal_failure_or_unreadable_result_is_no_answer(self):
        for status, rows, reason in [
                ({"Rejected": {"error": "NotPermitted"}}, [], "not_permitted"),
                ({"Failed": {"error": "failed"}}, [], "Failed"),
                ({"Cancelled": {}}, [], "Cancelled"), ("Accepted", [], "Accepted"),
                ({"Unknown": {}}, [], "did not complete"),
                ({"Completed": {"output": {"Failed": {}}}}, [], "did not complete"),
                ({"Completed": {"output": {"value": None}}}, [], "did not complete"),
                ({"Completed": {"output": {}, "error": "bad"}}, [], "did not complete"),
                (self.session.status, [{"id": "play", "status": "lost"}], "no valid list"),
                ({"Completed": None}, [], "did not complete"),
                ({"Completed": {}}, [], "did not complete"),
                (self.session.status, "denied", "not_permitted"),
                (self.session.status, None, "no valid list"),
                (self.session.status, [dict(self.play, id=None)], "no valid list"),
                (self.session.status, [{"id": "play", "status": "cancelled"}], "play cancelled"),
                (self.session.status, [{"id": "play", "status": "undone"}], "play undone"),
                (self.session.status, [{"id": "play", "status": "failed"}], "play failed")]:
            with self.subTest(reason=reason):
                self.driver.answered.clear()
                self.driver.resolves_sent.clear()
                self.session.rows, self.session.status, self.session.after = [self.play], status, [rows]
                with self.assertRaisesRegex(walk.Failed, reason):
                    self.driver.op_answer(self.PLAY)

    def test_resolve_requires_the_sessions_versioned_reply(self):
        from unittest.mock import patch
        control = self.session.control
        version = walk.real_apps.FRAME_VERSION
        for outer in [{}, {"version": version + 1}, {"version": float(version)},
                      {"version": str(version)}, {"version": version, "status": "Failed"}]:
            def changed(request):
                response = control(request)
                if "Invoke" in request.get("message", {}):
                    return dict(outer, message=response["message"])
                return response

            self.driver.resolves_sent.clear()
            self.session.rows, self.session.after = [self.play], [[]]
            with self.subTest(outer=outer), patch.object(self.session, "control", changed):
                with self.assertRaisesRegex(walk.Failed, "invalid resolve frame"):
                    self.driver.op_answer(self.PLAY)
                self.assertFalse(self.driver.answered)

    def test_lost_receipt_is_a_step_failure_and_never_replays(self):
        control = self.session.control

        def malformed(request, timeout=30):
            response = control(request, timeout)
            if "Invoke" in request.get("message", {}):
                return json.loads("{")
            return response

        self.session.control = malformed
        self.session.rows, self.session.after = [self.network], [[]]
        self.assertIn("invalid receipt", self.music_step()["failed"])
        self.assertFalse(self.driver.answered)
        self.session.rows = [self.network]
        self.assertIn("already answered", self.music_step()["failed"])
        self.assertEqual(len(self.session.calls), 1)

    def test_shell_provides_the_program_question_on_the_persons_invocation(self):
        self.session.rows = [dict(self.network, action="so.tilo.shell#answer")]
        self.session.after = [[]]
        self.driver.op_answer(self.NETWORK)
        self.assertEqual(self.session.calls, [
            ({"resource": "here/network", "action": "resolve"}, {"resolution": "approve"})])

    def test_resource_description_and_a_device_specific_card(self):
        self.network.update(action="app.network:here:so.tilo.music#answer")
        self.network["asked"]["record"]["device"] = "here-only"
        self.play.update(by={"kind": "app", "id": "so.tilo.music"})
        self.play["asked"].update(verb="Lire", offers=["approve", "approve_and_grant", "decline"])
        self.session.rows = [self.network]
        self.session.after = [[self.play], []]
        self.assertNotIn("failed", self.music_step())
        self.assertEqual(len(self.session.calls), 2)

    def test_a_decline_is_sent_as_offered(self):
        self.session.rows = [self.play]
        self.session.after = [[{"id": "play", "status": "failed"}]]
        self.driver.op_answer(dict(self.PLAY, resolution="decline"))
        self.assertEqual(self.session.calls, [
            ({"resource": "here/play", "action": "resolve"}, {"resolution": "decline"})])


class ChoosingFiles(unittest.TestCase):
    """The shell's question, its separate resolve receipt, and the original call's update."""

    class Session(AnsweringCalls.Session):
        def __init__(self, state, app="so.tilo.notes", save=None):
            super().__init__()
            self.state = state
            self.app = app
            self.window = wire_window(app)
            self.layout = wire_state(self.window, workspace="here")
            self.layout["peers"] = {"own": {"publisher": "ab" * 32, "user": "local"}}
            self.ident = str(walk.real_apps.uuid.uuid4())
            self.question = AnsweringCalls.call(
                self.ident, "session.asks#answer", {"program": {"app_id": app, "name": "Sketch"}},
                name="answer", words="Choose a file", files={
                    "mode": "save" if save else "open", "name": save, "many": False,
                    "types": [], "folder": str(state / "home")})
            self.question["action"] = "so.tilo.shell#answer"
            self.question["asked"]["record"]["device"] = "ab" * 32
            self.after = [[]]
            self.update = {"state": "succeeded", "invocation": self.ident, "output": {}}
            self.button = "Import"
            self.clicks = 0
            self.export = None
            self.now = 4

        def launch(self, app, deadline):
            assert app == self.app
            return self.window

        def control(self, request, timeout=30):
            message = request.get("message", {})
            if request.get("op") == "state_dump":
                return {"state": self.layout}
            if request.get("op") == "windows":
                windows = [self.window] if request.get("app_id", self.app) == self.app else []
                return {"answer": {"windows": windows}}
            if request.get("op") == "list_targets":
                return {"targets": [{"name": self.button, "rect": [100, 100, 200, 30],
                                     "pressable": True}]}
            if request.get("op") == "click_at":
                self.clicks += 1
                self.rows = [self.question]
                self.now = 6
                return {"ok": {}}
            if "ResourceRead" in message:
                reply = super().control(request)
                reply["message"]["ResourceReading"]["correlation"] = message["ResourceRead"]["correlation"]
                return reply
            if "Observe" in message:
                assert message["Observe"]["invocation"] == self.ident
                state = {"update": self.update} if self.update else None
                return walk.real_apps.frame({"Update": {"invocation": self.ident, "state": state,
                                                       "correlation": message["Observe"]["correlation"]}})
            reply = super().control(request, timeout)
            if "Invoke" in message and self.export:
                self.export.write_bytes(b"fictional export")
            return reply

    def setUp(self):
        import tempfile
        self.state = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.folder = self.state / "home"
        self.folder.mkdir()
        self.note = self.folder / "Piers #2.md"
        self.note.write_text("A fictional pier")
        self.enterContext(mock.patch.object(walk, "session_person", return_value="local"))
        self.enterContext(mock.patch.object(walk.time, "time", side_effect=lambda: self.session.now))
        self.enterContext(mock.patch.dict(walk.never_came))
        self.driver = self.start()

    def start(self, app="so.tilo.notes", **kwargs):
        self.session = self.Session(self.state, app, **kwargs)
        return walk.Walk({"tl": {"id": app}}, "tl", self.state, self.state, session=self.session)

    def press(self):
        self.driver.chooser_app = self.session.app
        self.driver.op_press_any(["Import"])

    def choose(self):
        return self.driver.op({"choose": {"name": self.note.name}})

    def test_each_live_choice_uses_the_declared_app_and_file_once(self):
        for path, spec in steps():
            for variant in named_variants(spec):
                for step in spec["steps"]:
                    ops = step.get("ops", [])
                    if isinstance(ops, dict):
                        ops = ops.get(variant, [])
                    for i, op in enumerate(ops):
                        if "choose" not in op:
                            continue
                        with self.subTest(walk=path.stem, step=step["id"], choice=op):
                            app = spec[variant]["id"]
                            choice = op["choose"]
                            file = self.folder / (choice.get("name") or Path(choice["path"]).name)
                            save = (path.stem, step["id"]) in (
                                ("contacts", "export-vcard"), ("slides", "export"))
                            opened = [o for o in ops[:i] if "open" in o]
                            requester = "so.tilo.notes" if path.stem == "access-view" else app
                            suggested = "Untitled.pptx" if path.stem == "slides" else file.name
                            driver = self.start(requester, save=suggested if save else None)
                            driver.unmade = {}
                            driver.v["id"] = app
                            s = self.session
                            if save:
                                s.export = file
                            else:
                                file.write_text("fictional fixture")
                            trigger = ops[i - 1]
                            selector = trigger.get("press") or trigger["press_any"][0]
                            s.button = selector["menuitem"] if isinstance(selector, dict) else selector
                            result = driver.step(1, {"id": step["id"], "said": step["said"],
                                                     "ops": [*opened, trigger, op], "shot": False})
                            self.assertNotIn("failed", result, result.get("failed"))
                            self.assertEqual(result["ops"][-1]["found"]["chose"], str(file))
                            self.assertEqual(s.clicks, 1)
                            self.assertEqual(s.calls, [
                                ({"resource": "here/" + s.ident, "action": "resolve"},
                                 {"resolution": "approve", "files": [file.as_uri()]})])

    def test_recorded_and_synthetic_calls_and_an_optional_multiple_pick(self):
        for synthetic in (True, False):
            self.driver = self.start()
            s = self.session
            q = s.question
            if synthetic:
                q.update(action="session.asks#answer", by={"kind": "program", "id": s.app})
            else:
                q["action"] = "chooser:1:3#answer"
                s.after = [[dict(q, status="ended", asked=None, person=None)]]
            q["asked"]["files"].update(many=True, types=[{"label": "Markdown", "patterns": ["*.md"]}])
            self.press()
            self.assertEqual(self.choose()["question"], s.ident)
            self.assertEqual(s.calls[0][1]["files"], [self.note.as_uri()])
            with self.assertRaises(walk.Failed):
                self.choose()
            self.assertEqual(len(s.calls), 1)

    def test_no_answer_to_a_different_stale_or_ambiguous_request(self):
        for change in ({"by": {"program": {"app_id": "so.tilo.music"}}},
                       {"by": {"app": {"app": "so.tilo.notes"}}}, {"workspace": "away"},
                       {"action": "session.asks#other"}, {"askedAtMs": 4000}, {"askedAtMs": 7000},
                       {"answeredBy": "other"}, {"offers": ["decline"]}, {"takes": [{}]},
                       {"files": None}, {"files": {}}, {"files.mode": "save"},
                       {"files.mode": "folder"}, {"files.many": 1}, {"files.types": [{}]},
                       {"files.types": [{"label": "Image", "patterns": ["*.png"]}]},
                       {"record.device": "cd" * 32}, {"record.workspace": "away"},
                       {"record.record": "other"}, {"row.started_ms": 3999}, {"row.person": "other"},
                       {"row.action": "app.network:here:so.tilo.notes#answer"},
                       {"row.status": "cancelled"}, {"duplicate": True}, {"extra": True}):
            with self.subTest(change=change):
                self.driver = self.start()
                self.press()
                s = self.session
                key, value = next(iter(change.items()))
                if key == "duplicate":
                    s.rows.append(s.question)
                elif key == "extra":
                    s.rows.append(self.Session(self.state, "so.tilo.music").question)
                else:
                    parent, _, field = key.rpartition(".")
                    q = s.question
                    target = q if parent == "row" else q["asked"][parent] if parent else q["asked"]
                    target[field] = value
                with self.assertRaises(walk.Failed):
                    self.choose()
                self.assertEqual(s.calls, [])

    def test_the_same_menu_row_reported_twice_opens_just_one_chooser(self):
        self.driver.chooser_app = self.session.app
        row = {"name": "Import", "rect": [100, 100, 200, 30], "pressable": True}
        with mock.patch.object(self.session, "targets", return_value=[row, dict(row)]):
            self.driver.op_press_any([{"menuitem": "Import"}])
        self.choose()
        self.assertEqual(self.session.clicks, 1)

    def test_only_one_visible_chooser_trigger_in_the_requesting_window(self):
        for case in ("duplicate", "menu tie", "other identity", "outside", "other person", "agent"):
            with self.subTest(case=case):
                self.driver = self.start()
                s = self.session
                self.driver.chooser_app = s.app
                own = s.layout["peers"]["own"]
                if case == "other person":
                    own["user"] = "elsewhere"
                if case == "agent":
                    own["agent"] = True
                targets = [{"name": "Import", "rect": [100, 100, 200, 30], "pressable": True}]
                if case in ("duplicate", "menu tie"):
                    targets.append(dict(targets[0], rect=[100, 200, 200, 30]))
                if case == "other identity":
                    targets.append(dict(targets[0], identity="other"))
                if case == "outside":
                    targets[0]["rect"][0] = 2000
                menu = case in ("menu tie", "other identity")
                selector = {"menuitem": "Import"} if menu else "Import"
                with mock.patch.object(s, "targets", return_value=targets), self.assertRaises(walk.Failed):
                    self.driver.op_press_any([selector])
                self.assertEqual((s.clicks, s.calls), (0, []))

    def test_switching_both_the_device_and_question_cannot_redirect_a_choice(self):
        self.press()
        s = self.session
        s.layout["peers"]["own"]["publisher"] = s.question["asked"]["record"]["device"] = "cd" * 32
        with self.assertRaises(walk.Failed):
            self.choose()
        self.assertEqual(s.calls, [])

    def test_a_prior_question_blocks_the_press_and_a_workspace_switch_blocks_the_answer(self):
        s = self.session
        s.rows = [s.question]
        with self.assertRaises(walk.Failed):
            self.press()
        self.assertEqual(s.clicks, 0)
        s.rows = []
        self.press()
        s.layout["workspace_tree"]["active"] = "away"
        with self.assertRaises(walk.Failed):
            self.choose()
        self.assertEqual(s.calls, [])

    def test_replacement_disappearance_and_redirect_before_resolve(self):
        for replacement in ([], [self.Session(self.state).question]):
            self.driver = self.start()
            self.press()
            s = self.session
            read = s.control
            def change(request):
                reply = read(request)
                if "ResourceRead" in request.get("message", {}):
                    s.rows = replacement
                return reply
            s.control = change
            with self.assertRaises(walk.Failed):
                self.choose()
            self.assertEqual(s.calls, [])
        self.driver = self.start()
        self.press()
        self.note.unlink()
        self.note.symlink_to(self.state / "outside.md")
        with self.assertRaises(walk.Failed):
            self.choose()
        self.assertEqual(self.session.calls, [])

    def test_neither_disappearance_nor_a_failed_or_unrelated_reply_proves_delivery(self):
        for what in ("missing", "cancelled", "failed", "wrong id", "bad output", "declined",
                     "accepted", "receipt", "late", "wrong correlation", "changed workspace",
                     "other question", "cancelled row"):
            with self.subTest(what=what):
                self.driver = self.start()
                self.press()
                s = self.session
                if what == "missing":
                    s.update = None
                if what in ("cancelled", "failed"):
                    s.update = {"state": what, "invocation": s.ident}
                if what == "wrong id":
                    s.update["invocation"] = "other"
                if what == "bad output":
                    s.update["output"] = {"value": "unexpected"}
                if what == "declined":
                    s.status = {"Rejected": {"error": "NotPermitted"}}
                if what == "accepted":
                    s.status = "Accepted"
                if what == "other question":
                    s.after = [[self.Session(self.state).question]]
                if what == "cancelled row":
                    s.after = [[dict(s.question, status="cancelled", asked=None)]]
                read = s.control
                def changed(request):
                    reply = read(request)
                    if "Invoke" in request.get("message", {}):
                        if what == "receipt":
                            reply["message"]["Receipt"]["invocation"] = "other"
                        if what == "late":
                            clock.return_value = 61
                        if what == "changed workspace":
                            s.layout["workspace_tree"]["active"] = "away"
                    if what == "wrong correlation" and "Observe" in request.get("message", {}):
                        reply["message"]["Update"]["correlation"] = 2
                    return reply
                s.control = changed
                with mock.patch.object(walk.time, "monotonic", return_value=0) as clock, \
                        mock.patch.object(walk.time, "sleep", side_effect=AssertionError("unexpected retry")):
                    with self.assertRaises(walk.Failed):
                        self.choose()
                self.assertEqual(len(s.calls), 1)
                self.assertIn(s.ident, self.driver.resolves_sent)
                self.assertEqual(s.clicks, 1)

    def test_after_cancellation_only_a_new_press_and_new_id_can_succeed(self):
        s = self.session
        self.press()
        s.update = {"state": "cancelled", "invocation": s.ident, "message": None}
        with self.assertRaises(walk.Failed):
            self.choose()
        s.now = 4
        self.press()
        with self.assertRaisesRegex(walk.Failed, "stale"):
            self.choose()
        self.assertEqual(len(s.calls), 1)

        self.session = fresh = self.Session(self.state)
        self.driver.session = fresh
        fresh.question["asked"]["files"]["types"] = [{"label": "Markdown", "patterns": []}]
        self.press()
        success = fresh.update
        fresh.update = {"state": "accepted", "invocation": fresh.ident}
        def finish(_wait):
            fresh.update = success
        with mock.patch.object(walk.time, "sleep", side_effect=finish):
            self.assertEqual(self.choose()["question"], fresh.ident)
        self.assertEqual((fresh.clicks, len(fresh.calls)), (1, 1))

    def test_no_question_or_unfinished_call_times_out_without_resubmitting(self):
        for missing in (True, False):
            self.driver = self.start()
            self.press()
            s = self.session
            if missing:
                s.rows = []
            else:
                s.update = {"state": "accepted", "invocation": s.ident}
            with mock.patch.object(walk.time, "monotonic", return_value=0) as clock, \
                    mock.patch.object(walk.time, "sleep", side_effect=lambda _: setattr(clock, "return_value", 61)):
                with self.assertRaisesRegex(walk.Failed, "timed out"):
                    self.choose()
            self.assertEqual(len(s.calls), 0 if missing else 1)
            self.assertEqual(s.clicks, 1)

    def test_save_requires_new_bytes_at_the_requested_path(self):
        for old in (True, False):
            self.driver = self.start("so.tilo.slides", save="Untitled.pptx")
            path = self.folder / "deck.pptx"
            if old:
                path.write_bytes(b"older deck")
            self.press()
            reason = "destination already exists" if old else "export was not created"
            timeout = walk.Failed(walk.TIMED_OUT + "the file chooser")
            with mock.patch.object(walk.time, "sleep", side_effect=timeout):
                with self.assertRaisesRegex(walk.Failed, reason):
                    self.driver.op_choose({"name": path.name, "mode": "save"})
            self.assertEqual(len(self.session.calls), 0 if old else 1)
            if old:
                path.unlink()


class ThePlacesAWalkPicks(unittest.TestCase):
    """A window's leading column holds its own places and, below them, what it shows:
    Tasks' Done list heads a group "Today" under the place Today, and a row taken for
    the place is the place, or a step's click folds that group open instead."""

    class Session:
        def __init__(self, targets):
            self._targets = targets

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            return [target for target in self._targets if target["name"] in names]

    def test_the_place_above_a_group_heading_is_the_row(self):
        group = {"name": "Today", "rect": [313, 625, 60, 20]}
        place = {"name": "Today", "rect": [40, 232, 120, 28]}
        session = self.Session([group, place])
        self.assertEqual(walk.row_of(session, {"rect": [0, 0, 1280, 800]}, "Today"), place)

    def test_the_higher_group_across_the_list_is_not_the_sidebar_row(self):
        group = {"name": "Today", "rect": [280, 132, 984, 37]}
        place = {"name": "Today", "rect": [0, 172, 280, 32]}
        window = {"rect": [0, 52, 1280, 660]}
        self.assertEqual(walk.row_of(self.Session([group, place]), window, "Today"), place)
        self.assertIsNone(walk.row_of(self.Session([group]), window, "Today"))

    def test_a_row_outside_the_leading_column_is_no_place(self):
        elsewhere = {"name": "Today", "rect": [400, 232, 120, 28]}
        session = self.Session([elsewhere])
        self.assertIsNone(walk.row_of(session, {"rect": [0, 0, 1280, 800]}, "Today"))


class TheAppRootAWalkReads(unittest.TestCase):
    """An app publishes a read on every record it draws, and Calendar draws a contacts book
    beside its own: the walk's read of the app's own record is the one on its root
    (`tl:<app>:root-…`), never the first read the app lists."""

    def test_the_root_is_the_apps_own_not_a_record_it_draws_beside_it(self):
        def row(resource):
            return {"action": {"address": {"resource": resource, "action": "read"}}}

        class Session:
            def actions(self, app=None):
                return [
                    row("tl:so.tilo.contacts:root-abc"),
                    row("tl:so.tilo.calendar:root-def"),
                    row("tl:so.tilo.calendar:root-def/k1"),
                ]

        self.assertEqual(walk.own_resource(Session(), "so.tilo.calendar"),
                         "tl:so.tilo.calendar:root-def")

    def test_an_app_naming_no_root_is_the_steps_finding(self):
        class Session:
            def actions(self, app=None):
                return []

        with self.assertRaises(walk.Failed):
            walk.own_resource(Session(), "so.tilo.calendar")


class TheListTheMachinesDaemonEnforces(unittest.TestCase):
    """The machine's files daemon enforces a list the session decides, and keeps what it was
    told for its next start. In a walk that list lives in the walk's state, seeded from the
    tree's shipped copy, as a device keeps its own at `/var/lib/tilo/fs-capabilities.json`:
    kept in the tree, it would change the tree a build's provenance is of, and the next
    session's prepare would refuse the build it was given."""

    def test_the_walks_own_copy_is_kept_and_the_trees_stays_the_shipped_list(self):
        import tempfile

        shipped = walk.REPO / "os/usr/share/tilo/fs-capabilities.json"
        before = shipped.read_bytes()
        with tempfile.TemporaryDirectory() as root:
            state = Path(root)
            acl = walk.machine_acl(state)
            self.assertEqual(acl, state / "files/fs-capabilities.json")
            self.assertEqual(acl.read_bytes(), before, "the shipped list seeds the walk's own")
            # What the session told the mount, kept for its next start.
            decided = b'{"capabilities":[{"id":"decided"}]}'
            acl.write_bytes(decided)
            self.assertEqual(walk.machine_acl(state).read_bytes(), decided)
        self.assertEqual(shipped.read_bytes(), before, "a walk never writes into the tree it walks")


class TheMachinesFilesDaemonAcrossSignIns(unittest.TestCase):
    """A device's files daemon serves its person's logins: a session signed in again on the
    same state reaches the daemon already serving it. A second daemon on the same cache cannot
    open its database, which the first holds, and the sign-in is told its workspace never
    came."""

    def test_a_session_started_again_reaches_the_daemon_already_serving_it(self):
        import tempfile

        class Running:
            def poll(self):
                return None

        with tempfile.TemporaryDirectory() as root:
            machine = walk.MachineFiles(Path(root), Path(root))
            # A machine was started for the walk's first sign-in.
            machine.account = object()
            machine.proc = Running()
            machine.thread = None
            told = machine.start()
            self.assertEqual(told["TILO_SESSION_MACHINE_FILES"], "1")
            self.assertIsInstance(machine.proc, Running, "the daemon serving is kept")
            self.assertIsNone(machine.thread, "a second daemon is not started beside it")


class TheMachinesWorkspace(unittest.TestCase):
    """The guest harness is root. Exercise its boundary with a synthetic mount and
    process runner, without changing accounts, starting a daemon or mounting anything."""

    def setUp(self):
        import tempfile
        from types import SimpleNamespace
        from unittest.mock import Mock, patch

        self.state = Path(self.enterContext(tempfile.TemporaryDirectory()))
        account = SimpleNamespace(pw_uid=1027, pw_gid=1053)
        with patch.dict(walk.os.environ, TILO_SESSION_USER="walker"), \
                patch.object(walk.os, "geteuid", return_value=0), \
                patch("pwd.getpwnam", return_value=account) as lookup:
            machine = self.machine = walk.MachineFiles(self.state, self.state)
            lookup.assert_called_once_with("walker")
        machine.WORKSPACE = self.state / "workspace"
        machine.MOUNTS = self.state / "mounts"
        machine.PIDFILE = self.state / "pid"
        machine.FAILED = self.state / "failed"
        machine.BLOB_SOCKET = self.state / "socket"
        self.entry = f"quickfs {machine.WORKSPACE} fuse rw,user_id=0,group_id=0 0 0\n"
        machine.MOUNTS.write_text(self.entry)
        self.folder = machine.WORKSPACE / ".workspaces" / "here"
        self.folder.mkdir(parents=True)
        session = Mock(account=account, state=self.state)
        session.state_dump.return_value = {"workspace_tree": {"active": "here"},
                                           "held_workspaces": [{"workspace": "here"}]}
        self.driver = walk.Walk({"tl": {}}, "tl", self.state, self.state,
                                session=session, machine=machine)
        self.commands = self.enterContext(patch.object(walk.subprocess, "run"))
        self.owner = ["setpriv", "--reuid=1027", "--regid=1053", "--init-groups", "--"]

    def test_launch_probes_as_the_same_account_it_names_to_the_daemon(self):
        from unittest.mock import Mock, patch
        machine = self.machine
        machine.MOUNTS.write_text("")

        def serve(argv, **kwargs):
            self.assertEqual(argv[argv.index("--native-owner") + 1], "1027:1053")
            self.assertEqual(argv[argv.index("--mount-point") + 1], str(machine.WORKSPACE))
            machine.MOUNTS.write_text(self.entry)
            return Mock(pid=4710, poll=Mock(return_value=None))

        self.commands.return_value = walk.subprocess.CompletedProcess([], 0, "", "")
        with patch.object(walk.subprocess, "Popen", side_effect=serve), \
                patch.object(Path, "is_socket", return_value=True):
            machine._launch()
        self.addCleanup(machine.log.close)
        self.commands.assert_called_once()
        self.assertEqual(self.commands.call_args.args[0],
                         self.owner + ["test", "-d", str(machine.WORKSPACE)])

    def test_only_the_owner_probes_the_mount_places_measures_and_chooses(self):
        from unittest.mock import patch

        machine = self.machine
        # A plain stat from the harness is denied, even while the owner sees the folder.
        original = Path.stat

        def guarded(path, *args, **kwargs):
            if path.is_relative_to(machine.WORKSPACE):
                raise PermissionError("root denied")
            return original(path, *args, **kwargs)

        def owner_command(argv, **kwargs):
            self.assertEqual(argv[:len(self.owner)], self.owner)
            command = argv[len(self.owner):]
            output = ""
            if command[:2] == ["test", "-d"]:
                self.assertIn(Path(command[-1]), (machine.WORKSPACE, self.folder))
                original(Path(command[-1]))
            elif command[0] == "install":
                if "-d" not in command:
                    Path(command[-1]).write_bytes(Path(command[-2]).read_bytes())
            elif command[:-1] == ["stat", "-c", "%s", "--"]:
                output = f"{original(Path(command[-1])).st_size}\n"
            elif command[:2] == ["test", "-f"]:
                original(Path(command[-1]))
            elif command[0] == "find":
                target = Path(command[1]) / command[command.index("-name") + 1]
                try:
                    output = f"f {original(target).st_size}"
                except FileNotFoundError:
                    output = ""
            elif command[:-1] == ["realpath", "--"]:
                original(Path(command[-1]).parent)
                output = command[-1] + "\n"
            else:
                self.fail(f"unexpected workspace command {command}")
            return walk.subprocess.CompletedProcess(argv, 0, output, "")

        self.commands.side_effect = owner_command
        self.enterContext(patch.object(Path, "stat", guarded))
        with self.assertRaises(PermissionError):
            self.folder.stat()
        self.assertTrue(machine.directory_ready(machine.WORKSPACE))
        placed = self.driver.op_pdf({"name": "a page.pdf"})
        page = self.folder / "a page.pdf"
        self.assertEqual(placed["bytes"], len(page.read_bytes()))
        self.assertGreater(placed["bytes"], 0)
        self.enterContext(patch.object(walk, "session_person", return_value="local"))
        account = self.driver.session.account
        for choice, target in (({"name": page.name}, page), ({"path": "$FILES/" + page.name}, page),
                               ({"name": "deck.pptx", "mode": "save"}, self.folder / "deck.pptx")):
            self.commands.reset_mock()
            save = choice.get("mode") == "save"
            session = ChoosingFiles.Session(self.state, save=target.name if save else None)
            if save:
                session.export = target
            session.account = account
            self.driver.session = session
            self.driver.chooser_app = session.app
            with patch.object(walk.time, "time", side_effect=lambda: session.now):
                self.driver.op_press_any(["Import"])
                self.driver.op({"choose": choice})
            self.assertIn(self.owner + ["realpath", "--", str(target)],
                          [call.args[0] for call in self.commands.call_args_list])
            self.assertEqual(session.calls, [
                ({"resource": "here/" + session.ident, "action": walk.ASKED_RESOLVE},
                 {"resolution": "approve", "files": [target.as_uri()]})])
        with self.assertRaises(PermissionError):
            page.stat()

    def test_no_root_owner_or_fallback_when_a_probe_is_denied(self):
        from types import SimpleNamespace
        from unittest.mock import patch
        with patch.object(walk.real_apps, "session_account", return_value=SimpleNamespace(pw_uid=0)):
            with self.assertRaisesRegex(walk.Failed, "non-root"):
                walk.MachineFiles(self.state, self.state)
        self.commands.return_value = walk.subprocess.CompletedProcess([], 1, "", "Permission denied")
        with self.assertRaisesRegex(walk.Failed, "Permission denied"):
            self.driver.files()
        self.assertEqual(self.commands.call_count, 1)
        self.assertEqual(self.commands.call_args.args[0], self.owner + ["test", "-d", str(self.folder)])
        self.driver.session.account = None
        with self.assertRaisesRegex(walk.Failed, "does not own"):
            self.driver.files()
        self.assertEqual(self.commands.call_count, 1)

    def test_a_bare_folder_or_a_foreign_mount_cannot_pass_or_be_detached(self):
        machine = self.machine
        machine.MOUNTS.write_text(self.entry.replace("workspace ", "workspace-other "))
        self.assertFalse(machine.directory_ready(self.folder))
        machine.unmount()
        for rows in (self.entry.replace("quickfs", "other"), self.entry.replace("fuse", "ext4"),
                     self.entry * 2):
            machine.MOUNTS.write_text(rows)
            with self.assertRaisesRegex(walk.Failed, "unexpected mount"):
                machine.unmount()
        self.commands.assert_not_called()

    def test_a_listed_mount_whose_owner_cannot_see_the_folder_is_not_ready(self):
        self.commands.return_value = walk.subprocess.CompletedProcess([], 1, "", "")
        self.assertFalse(self.machine.directory_ready(self.folder))
        self.commands.assert_called_once()

    def test_cleanup_finds_a_disconnected_mount_and_checks_it_went_away(self):
        machine = self.machine
        self.folder.rmdir()
        self.folder.parent.rmdir()
        machine.WORKSPACE.rmdir()
        machine.PIDFILE.touch()
        machine.FAILED.touch()
        self.commands.return_value = walk.subprocess.CompletedProcess([], 1, "", "busy")
        with self.assertRaisesRegex(walk.Failed, "busy"):
            machine.unmount()
        self.commands.reset_mock()

        def detach(argv, **kwargs):
            machine.MOUNTS.write_text("")
            return walk.subprocess.CompletedProcess(argv, 0, "", "")

        self.commands.side_effect = detach
        machine.stop()
        self.assertFalse(machine.PIDFILE.exists() or machine.FAILED.exists() or machine.mounted())
        machine.stop()
        self.commands.assert_called_once()
        self.assertEqual(self.commands.call_args.args[0],
                         ["umount", "--lazy", "--no-canonicalize", "--", str(machine.WORKSPACE)])


class TheCataloguesAListing(unittest.TestCase):
    """A session's own catalogue is read once and reused: a later read asks the revision
    without its rows, and answers the rows already read while that revision holds. A step's
    time is then the app's, not a whole catalogue read per lookup."""

    class Session(walk.real_apps.Session):
        def __init__(self, rows, revision):
            super().__init__(Path("/nonexistent"))
            self.rows = rows
            self.revision = revision
            self.readings = 0
            self.probes = 0
            self.last_query = None

        def control(self, request, timeout=30.0):
            query = request["message"]["CatalogueRequest"]["query"]
            self.last_query = query
            if query.get("max_results") == 0:
                self.probes += 1
                page = {"revision": self.revision}
            else:
                self.readings += 1
                page = {"revision": self.revision, "rows": self.rows, "exhausted": True}
            return {"message": {"CatalogueResponse": {"result": {"Ok": page}}}}

    def test_the_catalogue_is_read_once_while_its_revision_holds(self):
        session = self.Session([{"provider": "p"}], "r1")
        self.assertEqual(session.actions(""), [{"provider": "p"}])
        self.assertEqual(session.actions(""), [{"provider": "p"}])
        self.assertEqual(session.readings, 1)
        self.assertEqual(session.probes, 1)

    def test_a_listing_whose_revision_moved_is_read_again(self):
        session = self.Session([{"provider": "p"}], "r1")
        session.actions("")
        session.revision, session.rows = "r2", [{"provider": "q"}]
        self.assertEqual(session.actions(""), [{"provider": "q"}])
        self.assertEqual(session.readings, 2)

    def test_one_application_is_asked_for_as_such(self):
        session = self.Session([{"provider": "p"}], "r1")
        session.actions(app="so.tilo.notes")
        self.assertEqual(session.last_query.get("app_id"), "so.tilo.notes")


class ThePageItWrites(unittest.TestCase):
    def test_a_step_shows_both_versions_snapshots_and_what_each_found(self):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-test-"))
        report = {
            "walk": "notes",
            "steps": [{"id": "open", "said": "Open Notes on an empty notebook"}],
            "variants": {
                "rust": {"app": "so.tilo.notes", "session_start_ms": 1200, "steps": [dict(
                    id="open", said="Open Notes on an empty notebook",
                    ops=[{"launch": True, "found": {"count": 0}}],
                    shot=str(out / "shots/rust/01-open.png"))]},
                "tl": {"app": "so.tilo.notes", "session_start_ms": 900, "steps": [dict(
                    id="open", said="Open Notes on an empty notebook",
                    ops=[{"launch": True, "found": {"notes": None}}],
                    shot=str(out / "shots/tl/01-open.png"),
                    failed="no control for it")]},
            },
        }
        page = walk.write_report(report, out).read_text()
        self.assertIn("shots/rust/01-open.png", page)
        self.assertIn("shots/tl/01-open.png", page)
        self.assertIn("0 held", page)
        self.assertIn("no control for it", page.replace("stopped: no control for it", "no control for it"))

    def test_a_step_that_answered_a_question_or_read_an_action_says_what_it_found(self):
        """Two ops record `answered`: the question a walk answered (`resolution`), and the
        read whose answer it held (`read` and `is`). The page says each in its own words, and
        a read's record — which names no resolution — is no crash."""
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-test-"))
        report = {
            "walk": "api-tester",
            "steps": [
                {"id": "send", "said": "Send a request"},
                {"id": "status", "said": "Read the status it came back with"},
            ],
            "variants": {"rust": {"app": "so.tilo.api-tester", "session_start_ms": 1200, "steps": [
                dict(id="send", said="Send a request",
                     ops=[{"answer": "approve", "found": {
                         "answered": "Send GET example.com?", "resolution": "approve",
                         "question": "inv-1"}}]),
                dict(id="status", said="Read the status it came back with",
                     ops=[{"read": {"app": "so.tilo.api-tester", "operation": "read"},
                           "found": {"read": "so.tilo.api-tester read",
                                     "is": {"status": 200, "body": {"ok": True}},
                                     "answered": "{\"status\": 200, \"body\": {\"ok\": true}}"}}]),
            ]}},
        }
        page = walk.write_report(report, out).read_text()
        self.assertIn("answered Send GET example.com? with approve", page)
        self.assertIn('so.tilo.api-tester read answered: status: 200, body: {"ok": true}', page)

    def test_the_question_a_step_answered_shows_in_the_page_as_it_stood(self):
        """The `answer` op shoots the card before it answers it, and the page links that shot
        beside the step's: the walk's evidence is what the person was shown, not only that a
        call waited."""
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-test-"))
        report = {
            "walk": "mail",
            "steps": [{"id": "discard", "said": "Discard the draft"}],
            "variants": {"rust": {"app": "so.tilo.mail", "session_start_ms": 900, "steps": [dict(
                id="discard", said="Discard the draft",
                ops=[{"answer": "approve", "found": {
                    "answered": "Delete draft", "resolution": "approve",
                    "question": "inv-1", "shot": "04-discard-asked"}}],
                shot=str(out / "shots/rust/04-discard.png"),
                shots_held=[{"shot": "04-discard-asked",
                             "path": str(out / "shots/rust/04-discard-asked.png")}])]}},
        }
        page = walk.write_report(report, out).read_text()
        self.assertIn("asked: ![](shots/rust/04-discard-asked.png)", page)

    def test_the_page_beside_main_links_the_question_a_step_answered(self):
        """The lane's page links every shot the step took, the question among them."""
        import tempfile
        now_dir = Path(tempfile.mkdtemp(prefix="app-walk-now-"))
        out = now_dir / "out"
        out.mkdir()
        (now_dir / "walk.json").write_text(json.dumps({
            "walk": "mail",
            "steps": [{"id": "discard", "said": "Discard the draft"}],
            "variants": {"tl": {"app": "so.tilo.mail", "session_start_ms": 900, "steps": [dict(
                id="discard", said="Discard the draft",
                shot=str(now_dir / "shots/tl/04-discard.png"),
                shots_held=[{"shot": "04-discard-asked",
                             "path": str(now_dir / "shots/tl/04-discard-asked.png")}])]}},
        }))
        page = walk.write_side_by_side(now_dir, None, out).read_text()
        self.assertIn("shots/tl/04-discard-asked.png", page)


def found(*steps, live="rust", variant="rust", work=None, measured=None, timed=None):
    """A summary as the walk writes one: `steps` are (id, walked, took_ms[, controls]),
    `work` and `measured` map a step's id to what its processes ran and what a person
    waited."""
    work, measured, timed = work or {}, measured or {}, timed or set()
    return {"walk": "switcher", "live": live, "commit": "c0ffee", "versions": {variant: {
        "steps": {s[0]: {"walked": s[1], "took_ms": s[2],
                         **({"work_ms": work[s[0]]} if s[0] in work else {}),
                         **({"measured_ms": measured[s[0]]} if s[0] in measured else {}),
                         **({"timed": True} if s[0] in timed else {}),
                         **({"controls": s[3]} if len(s) > 3 else {}),
                         **({} if s[1] else {"failed": "not on screen"})}
                  for s in steps}}}}


class HoldingAWalkToItsBaseline(unittest.TestCase):
    def test_the_same_walk_finds_nothing(self):
        before = found(("open", True, 800), ("alt-tab", True, 300))
        self.assertEqual(walk.compare(before, before)["regressions"], [])

    def test_a_run_narrowed_to_steps_is_held_to_those_steps_alone(self):
        before = found(("open", True, 800), ("alt-tab", True, 300))
        now = found(("alt-tab", True, 300))
        self.assertEqual([r["step"] for r in walk.compare(now, before)["regressions"]],
                         ["open"])
        held = walk.narrow_summary(before, ["alt-tab"])
        self.assertEqual(walk.compare(now, held)["regressions"], [])
        self.assertEqual(walk.narrow_summary(before, None), before)

    def test_a_step_main_walked_and_this_tree_does_not_is_a_regression(self):
        before = found(("open", True, 800), ("alt-tab", True, 300))
        now = found(("open", True, 800), ("alt-tab", False, 300))
        regressions = walk.compare(now, before)["regressions"]
        self.assertEqual([r["step"] for r in regressions], ["alt-tab"])
        self.assertIn("not on screen", regressions[0]["why"])

    def test_a_step_main_could_not_walk_either_is_not_one(self):
        before = found(("open", True, 800), ("people", False, 100))
        now = found(("open", True, 800), ("people", False, 100))
        self.assertEqual(walk.compare(now, before)["regressions"], [])

    def test_a_step_walked_under_the_name_its_app_has_now_is_kept(self):
        """The Rust Writer's step went with the app; the walk opens the tilolang
        Writer under its own step name, and the person's way in is walked all the
        same (`app-walks/steps-moved.json`)."""
        before = found(("open-word-processor", True, 800), ("signed-in", True, 100))
        now = found(("open-tl-word-processor", True, 900), ("signed-in", True, 100), variant="tl")
        now["live"] = "tl"
        original = walk.steps_moved
        walk.steps_moved = lambda: {"open-word-processor": {"to": "open-tl-word-processor"}}
        try:
            self.assertEqual(walk.compare(now, before)["regressions"], [])
        finally:
            walk.steps_moved = original

    def test_a_step_whose_new_name_did_not_walk_is_still_a_regression(self):
        before = found(("open-sheets", True, 800))
        now = found(("open-tl-sheets", False, 30000), variant="tl")
        now["live"] = "tl"
        original = walk.steps_moved
        walk.steps_moved = lambda: {"open-sheets": {"to": "open-tl-sheets"}}
        try:
            regressions = walk.compare(now, before)["regressions"]
        finally:
            walk.steps_moved = original
        self.assertEqual([r["step"] for r in regressions], ["open-sheets"])
        self.assertIn("open-tl-sheets did not walk", regressions[0]["why"])

    def test_an_ordinary_walk_fails_on_no_step_s_time(self):
        """Every step's time is recorded as information; an app's speed is guarded by its own
        timed check (`app-walk-timing/{app}`), not by the walk every lane runs."""
        before = found(("open", True, 800), ("alt-tab", True, 300))
        slow = found(("open", True, 9000), ("alt-tab", True, 300),
                     work={"open": 1200}, measured={"open": 9000})
        self.assertEqual(walk.compare(slow, before)["regressions"], [])
        self.assertEqual(walk.compare(slow, before, timing=True)["regressions"], [])

    def test_the_timed_check_holds_only_the_guarded_steps_and_only_their_work(self):
        before = found(("bold", True, 1198), ("ruler", True, 400),
                       work={"bold": 300, "ruler": 100}, timed={"bold"})
        # The node made both steps wait, and the ruler's work grew; only the guarded step counts.
        same = found(("bold", True, 3228), ("ruler", True, 4000),
                     work={"bold": 320, "ruler": 900}, timed={"bold"})
        self.assertEqual(walk.compare(same, before, timing=True)["regressions"], [])
        # A guarded step that does twice the work and the margin more is slower for a person.
        more = found(("bold", True, 3228), ("ruler", True, 400),
                     work={"bold": 900, "ruler": 900}, timed={"bold"})
        self.assertEqual(
            [r["why"] for r in walk.compare(more, before, timing=True)["regressions"]],
            ["slower: 900 ms of work, was 300 ms"])

    def test_a_guarded_step_whose_work_was_not_measured_fails(self):
        """A guard that could not measure does not pass unseen."""
        before = found(("bold", True, 1198), work={"bold": 300}, timed={"bold"})
        missing_now = found(("bold", True, 3228), timed={"bold"})
        self.assertEqual(
            [r["why"] for r in walk.compare(missing_now, before, timing=True)["regressions"]],
            ["the app's work for this guarded step was not measured"])
        no_work_before = found(("bold", True, 1198), timed={"bold"})
        measured = found(("bold", True, 3228), work={"bold": 320}, timed={"bold"})
        self.assertEqual(
            [r["why"] for r in walk.compare(measured, no_work_before, timing=True)["regressions"]],
            ["the baseline holds no work for this guarded step: record the walk's baseline again"])

    def test_the_summary_keeps_the_work_a_step_did_and_that_it_is_guarded(self):
        report = {"walk": "docs", "live": "tl", "commit": "c0ffee", "variants": {"tl": {
            "steps": [{"id": "bold", "took_ms": 4307, "measured_ms": 3228, "work_ms": 320,
                       "waited_ms": 2810, "timed": True, "controls": ["Bold"]}]}}}
        kept = walk.summary(report)["versions"]["tl"]["steps"]["bold"]
        self.assertEqual((kept["work_ms"], kept["waited_ms"], kept["measured_ms"], kept["timed"]),
                         (320, 2810, 3228, True))
        before = found(("bold", True, 1198), work={"bold": 300}, timed={"bold"})
        self.assertEqual(walk.compare(walk.summary(report), before, timing=True)["regressions"],
                         [])

    def test_a_walk_runs_through_its_last_guarded_step(self):
        spec = {"app": "docs", "steps": [{"id": "open"}, {"id": "heading"},
                                         {"id": "bold", "timed": True},
                                         {"id": "restart-app"}]}
        self.assertEqual(walk.steps_through_last_timed(spec), ["open", "heading", "bold"])
        with self.assertRaises(walk.Failed):
            walk.steps_through_last_timed({"app": "notes", "steps": [{"id": "open"}]})

    def test_the_replacement_is_held_to_what_a_person_got_on_main(self):
        """The tilolang shell, after the Rust one is deleted, is held to the
        Rust shell's baseline: the walk is of the switcher, not of a binary."""
        before = found(("open", True, 800), ("alt-tab", True, 300), live="rust")
        now = found(("open", True, 700), ("alt-tab", False, 300), live="tl", variant="tl")
        comparison = walk.compare(now, before)
        self.assertEqual(comparison["held_to"], {"tl": "rust"})
        self.assertEqual([r["step"] for r in comparison["regressions"]], ["alt-tab"])

    def test_controls_gone_are_listed_only_against_the_same_version(self):
        before = found(("open", True, 800, ["Launcher", "Search"]))
        now = found(("open", True, 800, ["Launcher"]))
        self.assertEqual(walk.compare(now, before)["controls_gone"][0]["controls"], ["Search"])
        other = found(("open", True, 800, ["Apps"]), variant="tl")
        self.assertEqual(walk.compare(other, before)["controls_gone"], [])

    def test_a_retired_version_is_not_walked_and_the_live_one_is_what_is_left(self):
        spec = {"rust": {"native": "no-such-app-anywhere"}, "tl": {"package": "notes"},
                "live": "rust"}
        self.assertFalse(walk.present(spec, "rust"))
        self.assertTrue(walk.present(spec, "tl"))
        self.assertEqual(walk.live_of(spec, ["tl"]), "tl")


class NoStepThatFailedIsExcused(unittest.TestCase):
    """Every step that does not walk fails its walk, whether or not main's
    baseline shares the failure: one excused there would read green on main, and
    neither its fix nor its getting worse would be seen."""

    def test_every_step_that_did_not_walk_fails_the_walk(self):
        now = found(("open", True, 900), ("add", False, 30000), ("delete", False, 10000), variant="tl")
        self.assertEqual([(s["version"], s["step"], s["why"]) for s in walk.unwalked(now)],
                         [("tl", "add", "not on screen"), ("tl", "delete", "not on screen")])

    def test_a_walk_that_walked_every_step_has_nothing_to_excuse(self):
        self.assertEqual(walk.unwalked(found(("open", True, 900), ("add", True, 400))), [])


class ABaselineHoldsTheSlowestOfMainsRuns(unittest.TestCase):
    """One quick run on an idle node must not make main's next ordinary run read
    as slower: the baseline keeps each step's slowest time main has shown."""

    def test_a_quick_run_does_not_lower_the_time_a_step_is_held_to(self):
        before = found(("open-agent", True, 5100), ("open-today", True, 3700))
        quick = found(("open-agent", True, 1200), ("open-today", True, 4000))
        kept = walk.rebaseline(quick, before)
        steps = kept["versions"]["rust"]["steps"]
        self.assertEqual((steps["open-agent"]["took_ms"], steps["open-today"]["took_ms"]), (5100, 4000))
        ordinary = found(("open-agent", True, 5000), ("open-today", True, 3900))
        self.assertEqual(walk.compare(ordinary, kept)["regressions"], [])

    def test_what_the_new_run_found_is_what_the_baseline_says(self):
        before = found(("open", True, 900), ("alt-tab", False, 10000))
        now = found(("open", False, 30000), ("alt-tab", True, 400))
        steps = walk.rebaseline(now, before)["versions"]["rust"]["steps"]
        self.assertEqual({k: (v["walked"], v["took_ms"]) for k, v in steps.items()},
                         {"open": (False, 30000), "alt-tab": (True, 400)})

    def test_a_real_slowdown_is_still_one(self):
        """The baseline keeps the slowest work main has shown, and a guarded step past twice it
        and the margin more is a regression."""
        kept = walk.rebaseline(found(("bold", True, 1300), work={"bold": 130}, timed={"bold"}),
                               found(("bold", True, 1000), work={"bold": 100}, timed={"bold"}))
        self.assertEqual(kept["versions"]["rust"]["steps"]["bold"]["work_ms"], 130)
        regressions = walk.compare(found(("bold", True, 4000), work={"bold": 900}, timed={"bold"}),
                                   kept, timing=True)["regressions"]
        self.assertEqual([r["step"] for r in regressions], ["bold"])


class HoldingTheCapabilitiesToMain(unittest.TestCase):
    """Every action main published is still published, or the change that took
    it away names where it lives now (core.md, "The rule for every piece")."""

    def catalogue(self, *keys, variant="rust"):
        summary = found(("catalogue", True, 100), variant=variant)
        summary["versions"][variant]["steps"]["catalogue"]["catalogue"] = {
            key: {"label": key.rsplit("#", 1)[-1], "params": []} for key in keys}
        return summary

    def test_a_capability_that_went_with_no_place_named_is_a_regression(self):
        before = self.catalogue("so.tilo.tasks tasks.task#check", "so.tilo.tasks tasks.task#due-today")
        now = self.catalogue("so.tilo.tasks tasks.task#check")
        original, walk.moved = walk.moved, lambda: {}
        try:
            regressions = walk.compare(now, before)["regressions"]
        finally:
            walk.moved = original
        self.assertEqual(len(regressions), 1)
        self.assertIn("so.tilo.tasks tasks.task#due-today", regressions[0]["why"])

    def test_a_capability_moved_to_its_new_place_is_kept(self):
        before = self.catalogue("so.tilo.tasks tasks.task#check")
        now = self.catalogue("so.tilo.lang.tasks tl.so.tilo.lang.tasks.Task#check", variant="tl")
        original = walk.moved
        walk.moved = lambda: {"so.tilo.tasks tasks.task#check": {
            "to": "so.tilo.lang.tasks tl.so.tilo.lang.tasks.Task#check", "test": "walk/tasks"}}
        try:
            self.assertEqual(walk.compare(now, before)["regressions"], [])
        finally:
            walk.moved = original

    def test_deleting_the_version_a_person_got_holds_what_is_live_now_to_it(self):
        """The Rust shell goes and the tilolang one stays: an action only the Rust
        one published must be published by the tilolang one or named in the
        record, even though the tilolang one is held to its own baseline too."""
        banner = "so.tilo.session notifications.banners#snooze"
        before = self.catalogue("so.tilo.session desktop:shell#search", banner)
        before["versions"]["tl"] = self.catalogue(
            "so.tilo.session desktop:shell#search", variant="tl")["versions"]["tl"]
        now = self.catalogue("so.tilo.session desktop:shell#search", variant="tl")
        now["live"] = "tl"
        original, walk.moved = walk.moved, lambda: {}
        try:
            regressions = walk.compare(now, before)["regressions"]
        finally:
            walk.moved = original
        self.assertEqual([(r["version"], r["against"]) for r in regressions], [("tl", "rust")])
        self.assertIn(banner, regressions[0]["why"])

    def test_new_capabilities_are_never_a_regression(self):
        before = self.catalogue("so.tilo.tasks tasks.task#check")
        now = self.catalogue("so.tilo.tasks tasks.task#check", "so.tilo.tasks tasks.task#snooze")
        self.assertEqual(walk.compare(now, before)["regressions"], [])


class TheRecordOfWhereACapabilityWent(unittest.TestCase):
    """`app-walks/moved.json`: the change that moved or deleted a capability
    names its new place and a test that drives it there. A key without both
    would silence a regression the walk should still report."""

    def test_every_moved_capability_names_a_place_and_a_test(self):
        record = walk.moved()
        self.assertTrue(record, "the record of moved capabilities is written")
        for key, place in record.items():
            with self.subTest(key=key):
                self.assertRegex(key, r"^\S+ \S+#\S+$")
                self.assertIsInstance(place, dict)
                self.assertRegex(place.get("to", ""), r"^\S+ \S+#\S+$")
                self.assertRegex(place.get("test", ""), r"^[^:]+(::\w+|:\d+)$")

    def test_every_named_test_is_in_the_repository(self):
        """A test is named `path::function`, which stays right as the file around it changes;
        `path:line`, which the next edit above it moves, is still read for the entries written
        that way."""
        repo = HERE.parents[1]
        for key, place in walk.moved().items():
            with self.subTest(key=key):
                test = place["test"]
                path, _, name = test.partition("::")
                if not name:
                    path, _, name = test.rpartition(":")
                where = repo / path
                self.assertTrue(where.is_file(), f"{path} does not exist")
                text = where.read_text()
                if name.isdigit():
                    self.assertLessEqual(
                        int(name), len(text.splitlines()), f"{test} is past the end")
                else:
                    self.assertTrue(
                        re.search(rf"\bfn\s+{re.escape(name)}\b", text),
                        f"{path} has no test {name}")


class TheRecordOfWhereAStepWent(unittest.TestCase):
    """`app-walks/steps-moved.json`: a step that went with the app it opened names
    the step the walk opens its replacement with. A name that is no step of any
    walk, or an old name still walked, would hide the step it was meant to move."""

    def step_ids(self) -> set[str]:
        found = set()
        for path in sorted(walk.WALKS.glob("*.json")):
            if path in walk.TABLES:
                continue
            spec = json.loads(path.read_text())
            found |= {step.get("id") for step in spec.get("steps") or []}
        return found

    def test_every_step_named_now_goes_by_its_new_name(self):
        record = walk.steps_moved()
        self.assertTrue(record, "the record of moved steps is written")
        steps = self.step_ids()
        for old, place in record.items():
            with self.subTest(old=old):
                self.assertRegex(old, r"^\S+$")
                self.assertIsInstance(place, dict)
                self.assertRegex(place.get("to", ""), r"^\S+$")
                self.assertIn(place["to"], steps, f"{place['to']} is no step of any walk")
                self.assertNotIn(old, steps, "the old step is walked; it needs no record")


class NamingAControl(unittest.TestCase):
    TARGETS = [
        {"name": "new-note", "rect": [0, 0, 20, 20]},
        {"name": "Import Markdown", "rect": [0, 30, 80, 20]},
        {"name": "Something typed", "identity": "mavvhka7\x1fdpj7scfe", "rect": [10, 10, 1, 1]},
    ]

    class Session:
        def __init__(self, targets):
            self.found = targets

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            if not (names or identities or prefixes or doing is not None):
                return self.found
            return [t for t in self.found
                    if t.get("name") in names
                    or t.get("identity") in identities
                    or any(str(t.get("name") or "").startswith(p) for p in prefixes)
                    or (doing is not None
                        and (t.get("identity") or "").rsplit("\x1f", 1)[-1] == doing)]

    def test_a_name_finds_the_control_that_answers_to_it(self):
        found = walk.control(self.Session(self.TARGETS), "new-note")
        self.assertEqual(found["name"], "new-note")

    def test_an_identity_finds_the_control_that_does_what_it_names(self):
        found = walk.control(self.Session(self.TARGETS), "mavvhka7\x1fdpj7scfe")
        self.assertEqual(found["identity"], "mavvhka7\x1fdpj7scfe")

    def test_a_control_that_is_not_there_is_none_not_a_wrong_one(self):
        self.assertIsNone(walk.control(self.Session(self.TARGETS), "new-note-under"))
        self.assertIsNone(walk.control(self.Session(self.TARGETS), "nomavvhka7\x1fnothing"))

    def test_a_row_the_app_names_by_its_id_is_found_by_the_start_of_its_name(self):
        rows = [{"name": "note-7f3a", "rect": [0, 0, 200, 24]},
                {"name": "note-9c11", "rect": [0, 24, 200, 24]}]
        found = walk.control(self.Session(rows), {"prefix": "note-"})
        self.assertEqual(found["name"], "note-7f3a")


class PressingTheControlASelectorNames(unittest.TestCase):
    """A press lands on the control the selector named, by its own words where it has them.

    One action can draw more than one control: a question's Allow and Don't allow both run the
    record's `resolve`, and both carry its identity. Pressing by what it does then lands on the
    first drawn — the decline — so the words the selector matched are what the press names."""

    TARGETS = [
        {"name": "Don't allow",
         "identity": "240e2480\x1fresolve", "rect": [0, 0, 83, 32]},
        {"name": "Allow",
         "identity": "240e2480\x1fresolve", "rect": [90, 0, 56, 32]},
        {"identity": "row-7f3a\x1fopen", "rect": [0, 40, 200, 24]},
    ]

    class Session:
        def __init__(self, found):
            self.found = found
            self.pressed = []

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            if not (names or identities or prefixes or doing is not None):
                return self.found
            return [t for t in self.found
                    if t.get("name") in names
                    or t.get("identity") in identities
                    or any(str(t.get("name") or "").startswith(p) for p in prefixes)
                    or (doing is not None
                        and (t.get("identity") or "").rsplit("\x1f", 1)[-1] == doing)]

        def click_named(self, name, verb="activate"):
            self.pressed.append(("named", name))
            return {"ok": {}}

        def click_doing(self, identity, verb="activate"):
            self.pressed.append(("doing", identity))
            return {"ok": {}}

    def test_a_question_is_answered_by_the_words_the_selector_named(self):
        session = self.Session(self.TARGETS)
        walk.press(session, {"prefix": "Allow"})
        self.assertEqual(session.pressed, [("named", "Allow")])

    def test_press_uses_the_enabled_buttons_current_bounds_after_an_edit(self):
        class Form:
            def __init__(self):
                self.ready = False
                self.clicks = []

            def targets(self, **kwargs):
                enabled = self.ready
                self.ready = True
                return [{"name": "Save", "pressable": enabled,
                         "rect": [10, 90 if enabled else 40, 80, 30]}]

            def click_at(self, x, y):
                self.clicks.append((x, y))

        form = Form()
        walk.press(form, "Save")
        self.assertEqual(form.clicks, [(50, 105)])

    def test_a_control_with_no_words_is_pressed_by_what_it_does(self):
        session = self.Session(self.TARGETS)
        walk.press(session, {"doing": "open"})
        self.assertEqual(session.pressed, [("doing", "row-7f3a\x1fopen")])


class LaunchPress(unittest.TestCase):
    def test_second_note_waits_for_its_own_title_before_typing(self):
        from unittest.mock import Mock

        _, spec = walk.load_walk("notes")
        session = Mock(spec=walk.Session)
        driver = walk.Walk(spec, "tl", HERE, HERE, session=session)
        driver.press_control = Mock()
        old = {"name": "Title", "identity": "a\x1ftitle", "rect": [20, 20, 100, 36]}
        new = dict(old, identity="b\x1ftitle")
        session.targets.side_effect = [[old], [old], [], [new]]
        driver.op_press_for_new_field({"control": "New note", "field": {"doing": "title"}})
        driver.press_control.assert_called_once_with("New note")
        self.assertEqual(session.targets.call_count, 4)

    def test_new_note_uses_the_first_mapped_frame_and_never_retries_dispatch(self):
        from unittest.mock import Mock

        _, spec = walk.load_walk("notes")
        window = wire_window(spec["tl"]["id"], title="Notes")
        session = Mock(spec=walk.Session)
        session.windows.return_value = [window]
        session.state_dump.return_value = wire_state(window)
        session.targets.return_value = [{
            "name": "New note", "identity": "tl:so.tilo.notes:book\x1fnew_note",
            "role": "button", "actions": ["activate"], "pressable": True,
            "rect": [735, 447, 90, 32], "shown": [735, 447, 90, 32],
        }]
        driver = walk.Walk(spec, "tl", HERE, HERE, session=session)
        driver.asking = Mock()
        session.guarded = Mock(return_value={"ok": {}})
        step = {"control": "New note", "close": False, "deadline": 1}
        for code in ("client_not_visible", "client_not_at_origin"):
            session.control.reset_mock()

            def answer(req):
                if session.control.call_count == 1:
                    raise walk.Refused("list_targets", {"code": code})
                return client_control(session, req)

            session.control.side_effect = answer
            driver.op_early_press(step)
            session.guarded.assert_called_once_with(780, 463, "left")
            session.guarded.reset_mock()
        session.guarded.side_effect = walk.Refused("click_window_at", {"code": "client_changed"})
        with self.assertRaisesRegex(walk.Failed, "client_changed"):
            driver.op_early_press(step)
        session.guarded.assert_called_once()
        session.click_at.assert_not_called()


class AssistantProviderForm(unittest.TestCase):
    """Run just the operations after the edit, against published controls only."""

    def setUp(self):
        from unittest.mock import Mock, patch
        spec = walk.load_walk("assistant")[1]
        ops = next(s["ops"] for s in spec["steps"] if s["id"] == "provider")
        edit = next(i for i, op in enumerate(ops) if "type" in op)
        self.save, self.gone = ops[edit + 1:edit + 3]
        self.window = wire_window(spec["tl"]["id"], title="Assistant")
        self.session = Mock(spec=walk.Session)
        self.session.windows.return_value = [self.window]
        self.session.state_dump.return_value = wire_state(self.window)
        self.session.guarded = Mock(return_value={"ok": {}})
        self.session.control.side_effect = lambda req: client_control(self.session, req)
        self.addCleanup(self.session.click_at.assert_not_called)
        self.driver = walk.Walk(spec, "tl", HERE, HERE, session=self.session)
        self.driver.window = self.window
        self.button = {"name": "Save key", "identity": "tilo.view\x1fform-action",
                       "role": "button", "actions": ["activate"], "pressable": True,
                       "rect": [200, 180, 90, 32], "shown": [200, 180, 90, 32]}
        self.now = 0
        self.enterContext(patch.object(time, "monotonic", lambda: self.now))
        self.enterContext(patch.object(time, "sleep", self.advance))

    def advance(self, delay):
        self.now += delay

    def test_waits_only_for_the_first_client_listing(self):
        self.session.targets.return_value = [self.button]
        missing = walk.Refused("list_targets", {"code": "client_not_visible"})

        def listing(req):
            if self.now < 0.2:
                raise missing
            return client_control(self.session, req)

        self.session.control.side_effect = listing
        self.driver.op(self.save)
        self.session.guarded.assert_called_once_with(245, 196, "left")

    def test_losing_the_listing_after_finding_the_button_cancels_the_press(self):
        self.session.targets.return_value = [self.button]
        def listing(req):
            if self.session.control.call_count == 2:
                raise walk.Refused("list_targets", {"code": "client_not_visible"})
            return client_control(self.session, req)

        self.session.control.side_effect = listing
        with self.assertRaises(walk.Refused):
            self.driver.op(self.save)
        self.session.guarded.assert_not_called()

    def test_waits_for_the_edit_and_presses_once_at_the_new_bounds(self):
        disabled = dict(self.button, pressable=False, actions=[], rect=[200, 90, 90, 32], shown=[200, 90, 90, 32])
        def targets(**kwargs):
            if self.session.guarded.called:
                return []
            return [disabled if self.now < 0.2 else self.button]

        self.session.targets.side_effect = targets
        self.driver.op(self.save)
        self.session.guarded.assert_called_once_with(245, 196, "left")
        self.assertGreaterEqual(self.now, 0.2)
        self.driver.op(self.gone)

    def test_a_client_cannot_imitate_the_shell_frame(self):
        self.window["title"] = "Models & keys"
        area = self.window["surface"]["geometry"]
        frame = dict(self.button, name="Models & keys — Assistant", rect=area, shown=area,
                     identity="tl:so.tilo.shell:root-oomdh5mi\x1f5\x1fbring_forward")
        self.session.targets.return_value = [self.button, frame]
        with self.assertRaisesRegex(walk.Failed, "client control"):
            self.driver.op(self.save)
        self.session.guarded.assert_not_called()

    def test_frame_change_cancels_the_press(self):
        self.session.targets.return_value = [self.button]
        stamps = iter(["ab" * 32, "cd" * 32])
        self.session.control.side_effect = lambda req: dict(client_control(self.session, req), stamp=next(stamps))
        with self.assertRaisesRegex(walk.Failed, "changed before"):
            self.driver.op(self.save)
        self.session.guarded.assert_not_called()

    def test_only_the_button_in_the_edited_window_can_be_pressed(self):
        other = dict(self.button, rect=[200, 8, 90, 32], shown=[200, 8, 90, 32])
        self.session.targets.return_value = [other, self.button]
        self.driver.op(self.save)
        self.session.guarded.assert_called_once_with(245, 196, "left")

    def test_disabled_stays_bounded_and_gets_no_press(self):
        self.session.targets.return_value = [dict(self.button, pressable=False, actions=[])]
        with self.assertRaisesRegex(walk.Failed, "timed out"):
            self.driver.op(self.save)
        self.assertLessEqual(self.now, walk.PRESS_WITHIN + 0.11)
        self.session.guarded.assert_not_called()
        self.session.click_named.assert_not_called()

    def test_no_guess_at_a_missing_ambiguous_or_covered_button(self):
        for targets in ([dict(self.button, name="Save key elsewhere")],
                        [dict(self.button, identity="tl:so.tilo.settings:root\x1fsave")],
                        [dict(self.button, identity="tl:so.tilo.shell:root\x1fsave")],
                        [dict(self.button, shown=None)], [dict(self.button, pressable=None)],
                        [{k: v for k, v in self.button.items() if k != "pressable"}],
                        [self.button, dict(self.button, identity="another")],
                        [self.button, dict(self.button, name="Confirm", identity="overlay")]):
            with self.subTest(targets=targets), self.assertRaises(walk.Failed):
                self.session.targets.return_value = targets
                self.driver.op(self.save)
        self.session.guarded.assert_not_called()
        self.session.click_named.assert_not_called()
        self.session.click_doing.assert_not_called()

    def test_a_replacement_or_a_late_popup_cannot_take_the_press(self):
        for first, later in (
                ([dict(self.button, pressable=False, actions=[])], [dict(self.button, identity="replacement")]),
                ([self.button], [self.button, dict(self.button, name="Confirm", identity="popup")])):
            frames = iter([first])
            self.session.targets.side_effect = lambda **kw: next(frames, later)
            with self.subTest(later=later), self.assertRaises(walk.Failed):
                self.driver.op(self.save)
        self.session.guarded.assert_not_called()

    def test_focus_or_tab_change_during_lookup_cancels_the_press(self):
        for change in ({"active": False}, {"window": 2}, {"tab": 8}, {"workspace": "Other"}):
            self.session.windows.return_value = [self.window]

            def changed(**kwargs):
                self.session.windows.return_value = [dict(self.window, **change)]
                return [self.button]

            self.session.targets.side_effect = changed
            with self.subTest(change=change), self.assertRaises(walk.Failed):
                self.driver.op(self.save)
        self.session.guarded.assert_not_called()

    def test_an_acknowledged_press_still_has_to_close_the_form(self):
        self.session.targets.return_value = [self.button]
        self.driver.op(self.save)
        with self.assertRaisesRegex(walk.Failed, "still on screen.*Save key"):
            self.driver.op(self.gone)
        self.session.guarded.assert_called_once_with(245, 196, "left")

    def test_an_unacknowledged_press_fails_without_retry(self):
        self.session.targets.return_value = [self.button]
        self.session.guarded.return_value = {"refused": {}}
        with self.assertRaises(walk.Failed):
            self.driver.op(self.save)
        self.session.guarded.assert_called_once_with(245, 196, "left")


class PressingAControlByItsStableKey(unittest.TestCase):
    """A window's "…" and a page's "…" may say the same words; the window's carries a key no
    words name, and a step that names the key presses that one, never the first of the words."""

    TARGETS = [
        {"name": "More actions", "identity": "nav-more-open:content",
         "rect": [1044, 12, 32, 32]},
        {"name": "More actions", "identity": "detail~249.964~more",
         "rect": [1030, 192, 32, 32]},
    ]

    class Session:
        def __init__(self, found):
            self.found = found
            self.pressed = []

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            if not (names or identities or prefixes or doing is not None):
                return self.found
            return [t for t in self.found
                    if t.get("name") in names
                    or t.get("identity") in identities
                    or any(str(t.get("name") or "").startswith(p) for p in prefixes)]

        def click_named(self, name, verb="activate"):
            self.pressed.append(("named", name))
            return {"ok": {}}

        def click_doing(self, identity, verb="activate"):
            self.pressed.append(("doing", identity))
            return {"ok": {}}

    def test_a_step_naming_the_key_presses_that_button_not_the_first_of_its_words(self):
        session = self.Session(self.TARGETS)
        walk.press(session, {"key": "nav-more-open:content"})
        self.assertEqual(session.pressed, [("doing", "nav-more-open:content")])


class DiscoveringAViewsOwnControl(unittest.TestCase):
    """A control the view answers itself says its view's key as what it does: a discovering walk
    records it as the `doing` a step names it by, and a step that names it so presses that one."""

    TARGETS = [
        {"name": "Delete", "identity": "tilo.view\x1fx7k2m9qp.14/note-1", "rect": [0, 0, 60, 24]},
        {"name": "Delete", "identity": "tilo.view\x1fx7k2m9qp.14/note-2", "rect": [0, 30, 60, 24]},
    ]

    class Session:
        def __init__(self, found):
            self.found = found
            self.pressed = []

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            return [t for t in self.found
                    if t.get("name") in names or t.get("identity") in identities
                    or (doing is not None and t["identity"].rsplit("\x1f", 1)[-1] == doing)]

        def click_named(self, name, verb="activate"):
            self.pressed.append(("named", name))
            return {"ok": {}}

        def click_doing(self, identity, verb="activate"):
            self.pressed.append(("doing", identity))
            return {"ok": {}}

    def test_a_step_naming_the_key_presses_that_rows_control_not_the_first_of_its_words(self):
        session = self.Session(self.TARGETS)
        walk.press(session, {"doing": "x7k2m9qp.14/note-2"})
        self.assertEqual(session.pressed, [("doing", "tilo.view\x1fx7k2m9qp.14/note-2")])

    def test_a_discovering_walk_records_the_key_a_step_names_it_by(self):
        session = self.Session(self.TARGETS)
        walked = walk.Walk({"tl": {"id": "so.tilo.notes"}, "steps": []}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"), session=session)
        walked.discover = True
        found = walked.op({"must": ["Delete"]})
        self.assertEqual(found["identities"][0]["doing"], "x7k2m9qp.14/note-1")

    def test_a_step_naming_the_key_finds_that_rows_control(self):
        found = walk.control(self.Session(self.TARGETS), {"doing": "x7k2m9qp.14/note-2"})
        self.assertEqual(found["rect"], [0, 30, 60, 24])


class AControlAScrollHoldsOutOfView(unittest.TestCase):
    """A listing names the part of a control a person sees: `shown` is that part, `null` is a
    scroll holding it wholly past its edge, where the place it was laid out in still stands."""

    def test_a_shown_part_is_where_the_control_shows(self):
        self.assertTrue(walk.drawn({"name": "Appearance", "rect": [8, 396, 260, 32],
                                    "shown": [8, 396, 260, 32]}))

    def test_a_control_showing_nothing_is_not_drawn(self):
        self.assertFalse(walk.drawn({"name": "Appearance", "rect": [8, -404, 260, 32],
                                     "shown": None}))

    def test_a_listing_with_no_shown_part_is_read_where_it_laid_the_control(self):
        self.assertTrue(walk.drawn({"name": "Appearance", "rect": [8, 396, 260, 32]}))

    def test_writer_wheels_over_the_visible_anchor_and_waits_for_its_own_frame(self):
        from unittest.mock import Mock
        spec = walk.load_walk("files")[1]
        ops = next(step["ops"] for step in spec["steps"] if step["id"] == "writer")
        scroll, = [op for op in ops if "scroll" in op]
        session = Mock()
        app = "so.tilo.word-processor"
        row = {"app_id": app, "window": 2, "active": True, "frames": 1}
        session.windows.return_value = [row]
        session.presented_frames.side_effect = lambda: row["frames"]

        def targets(names, **_):
            label, = names
            anchor = label == "More actions for walk"
            return [{"name": label, "shown": [30, 60, 40, 20] if anchor or row["frames"] > 1
                     else None}]

        session.targets.side_effect = targets
        session.control.side_effect = lambda event: row.update(frames=2)
        driver = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"), session=session)
        self.assertEqual(driver.op(scroll)["turns"], 1)
        session.control.assert_called_once_with({"op": "scroll", "x": 50, "y": 70, "dy": -240})
        self.assertTrue(all(call.args == (app,) for call in session.windows.call_args_list))
        self.assertEqual(driver.op(scroll)["turns"], 0)
        session.control.assert_called_once()


class TheTurnAListIsWheeled(unittest.TestCase):
    """A wheel turn is read after the frame it drew, never before it.

    The controls are read as drawn, so a read taken before the turn's frame says the row did not
    move; the turn after it then scrolls past the row the first one brought into view — which is
    what a busy machine's second nudge did to the backups sheet, and what the driver kept too
    eager a read from doing."""

    SHEET = {"name": "Set up a backup", "rect": [304.0, 152.0, 600.0, 550.0]}
    CANCEL = {"name": "Cancel", "rect": [678.0, 658.0, 92.0, 32.0]}

    class Session:
        """A list whose turns stand where the frame after them draws them, and nowhere before."""

        def __init__(self):
            self.applied = 0
            self.pending = 0
            self.frames = 0
            self.scrolls = []

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            rows = [dict(TheTurnAListIsWheeled.SHEET), dict(TheTurnAListIsWheeled.CANCEL)]
            if "Calendar" in names:
                rows.append({"name": "Calendar",
                             "rect": [404.0, 700.0 - 60.0 * self.applied, 464.0, 52.0]})
            if not (names or identities or prefixes or doing is not None):
                return rows
            return [row for row in rows
                    if row["name"] in names
                    or row.get("identity") in identities
                    or any(row["name"].startswith(prefix) for prefix in prefixes)]

        def control(self, request):
            if request.get("op") == "scroll":
                self.scrolls.append(request["dy"])
                self.pending += 1
            return {"ok": {}}

        def presented_frames(self):
            if self.pending:
                self.applied += self.pending
                self.pending = 0
                self.frames += 1
            return self.frames

    def test_the_driver_reads_a_turn_only_after_its_frame(self):
        session = self.Session()
        walked = walk.Walk({"tl": {"id": "so.tilo.backups"}, "steps": []}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"), session=session)
        found = walked.op({"scroll_to": {"to": "Calendar", "in": "Set up a backup",
                                         "above": "Cancel"}})
        self.assertEqual(found["scrolled_to"], "Calendar")
        # Two turns bring the row into view; each is drawn before the next is decided on.
        self.assertEqual(found["turns"], 2)
        self.assertEqual(len(session.scrolls), 2)
        self.assertEqual(session.frames, 2)

    def test_a_row_moving_past_the_heading_is_scrolled_back_into_view(self):
        class Easing(self.Session):
            def targets(self, **filters):
                rows = super().targets(**filters)
                for row in rows:
                    if row["name"] == "Calendar" and self.applied:
                        row["rect"][1] = 500 if self.applied != 2 else 180
                        if self.applied == 1:
                            self.applied = 2
                return rows

        session = Easing()
        walked = walk.Walk({"tl": {"id": "so.tilo.backups"}, "steps": []}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"), session=session)
        walked.op({"scroll_to": {"to": "Calendar", "in": "Set up a backup",
                                  "above": "Cancel"}})
        self.assertEqual(len(session.scrolls), 2)
        self.assertGreater(session.scrolls[-1], 0)

    def test_a_clipped_row_above_the_sheet_guides_the_wheel(self):
        class Wheel(self.Session):
            def targets(self, **filters):
                rows = super().targets(**filters)
                for row in rows:
                    if row["name"] == "Calendar":
                        y = 30 + 60 * sum(self.scrolls)
                        row["rect"][1] = y
                        row["shown"] = row["rect"] if 250 <= y <= 598 else None
                return rows

        session = Wheel()
        walked = walk.Walk({"tl": {"id": "so.tilo.backups"}, "steps": []}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"), session=session)
        walked.op({"scroll_to": {"to": "Calendar", "in": "Set up a backup",
                                  "above": "Cancel"}})
        self.assertGreater(session.scrolls[0], 0)
        self.assertLess(len(session.scrolls), 4)

    def test_a_growing_sheet_keeps_the_row_above_its_current_actions(self):
        class Growing(self.Session):
            def targets(self, **filters):
                rows = super().targets(**filters)
                if self.applied:
                    for row in rows:
                        if row["name"] == "Set up a backup":
                            row["rect"] = [304, 152, 600, 660]
                        elif row["name"] == "Cancel":
                            row["rect"] = [678, 754, 92, 32]
                return rows

        session = Growing()
        walked = walk.Walk({"tl": {"id": "so.tilo.backups"}, "steps": []}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"), session=session)
        found = walked.op({"scroll_to": {"to": "Calendar", "in": "Set up a backup",
                                         "above": "Cancel"}})
        self.assertEqual(found["turns"], 1)
        self.assertEqual(len(session.scrolls), 1)


class AskingOnlyForTheControlsAStepNames(unittest.TestCase):
    """A step asks the session for the controls it names, not for every control the desktop
    shows: one ask per look, and an ask narrowed to the names, identities or prefixes named."""

    class Session:
        def __init__(self, found):
            self.found = found
            self.asks = []

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            self.asks.append({"names": list(names), "identities": list(identities),
                              "prefixes": list(prefixes), "doing": doing})
            return [t for t in self.found
                    if t.get("name") in names
                    or t.get("identity") in identities
                    or any(str(t.get("name") or "").startswith(p) for p in prefixes)
                    or (doing is not None
                        and (t.get("identity") or "").rsplit("\x1f", 1)[-1] == doing)]

    def walked(self, session):
        return walk.Walk({"tl": {"id": "so.tilo.notes"}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"), session=session)

    def test_a_press_asks_for_the_control_it_names(self):
        session = self.Session([{"name": "Save", "rect": [0, 0, 10, 10]}])
        self.walked(session).op({"must": ["Save"]})
        self.assertEqual(session.asks, [{"names": ["Save"], "identities": [],
                                         "prefixes": [], "doing": None}])

    def test_a_must_of_many_controls_asks_once(self):
        session = self.Session([{"name": "Save", "rect": [0, 0, 10, 10]},
                                {"name": "Close", "rect": [0, 20, 10, 10]}])
        found = self.walked(session).op({"must": ["Save", "Close"]})
        self.assertEqual(found["saw"], ["Save", "Close"])
        self.assertEqual(found["reads"], 1)
        self.assertEqual(len(session.asks), 1)
        self.assertEqual(sorted(session.asks[0]["names"]), ["Close", "Save"])

    def test_today_waits_for_both_open_tasks_before_checking_the_completed_one(self):
        spec = json.loads((HERE / "app-walks" / "tasks.json").read_text())
        ops = next(step["ops"] for step in spec["steps"] if step["id"] == "complete")
        start = ops.index({"select_row": "Today"}) + 1
        ready, gone = ops[start:start + 2]
        first = {"name": "Call the landlord", "rect": [10, 20, 180, 32]}
        second = {"name": "Ship the release", "rect": [10, 52, 180, 32]}
        closed = {"name": "Buy milk", "rect": [10, 84, 180, 32]}
        with mock.patch.object(walk, "patience", return_value=0):
            self.walked(self.Session([])).op(gone)
            for rows in ([], [first], [second], [first, dict(second, shown=None)],
                         [first, dict(second, name="Ship the release later")]):
                with self.subTest(rows=rows), self.assertRaises(walk.Failed):
                    self.walked(self.Session(rows)).op(ready)
            session = self.Session([first, second])
            driver = self.walked(session)
            driver.op(ready)
            self.assertEqual([ask["names"] for ask in session.asks], [[first["name"], second["name"]]])
            driver.op(gone)
            with self.assertRaises(walk.Failed):
                self.walked(self.Session([first, second, closed])).op(gone)

    def test_an_identity_asks_for_that_identity(self):
        session = self.Session([{"name": "Typed", "identity": "root\x1fedit",
                                 "rect": [0, 0, 10, 10]}])
        self.walked(session).op({"must": ["root\x1fedit"]})
        self.assertEqual(session.asks[0]["identities"], ["root\x1fedit"])


class APressOfAControlTheStepBeforeRevealed(unittest.TestCase):
    """A control the press before it made — a tab's content, a sheet a button opened — is
    offered a frame or more after that press: the walk waits to see it, as a person does, and
    presses it then, never pressing before it stands."""

    class Session:
        def __init__(self, offered_after):
            self.offered_after = offered_after
            self.looks = 0
            self.pressed = []

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            self.looks += 1
            if self.looks <= self.offered_after:
                return []
            return [{"name": "Add header", "rect": [0, 0, 10, 10]}]

        def click_named(self, name, verb="activate"):
            self.pressed.append(name)
            return {"ok": {}}

        def windows(self, app=None):
            return []

    def walked(self, session):
        walked = walk.Walk({"tl": {"id": "so.tilo.api-tester"}, "steps": []}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"), session=session)
        walked.PRESS_ANY_WITHIN = 0.2
        return walked

    def test_it_waits_for_the_control_to_be_offered_and_presses_it(self):
        session = self.Session(offered_after=2)
        found = self.walked(session).op({"press_any": ["Add header"]})
        self.assertEqual(found, {"pressed": "Add header"})
        self.assertEqual(session.pressed, ["Add header"])

    def test_a_control_never_offered_is_the_finding(self):
        session = self.Session(offered_after=10_000)
        found = self.walked(session).op({"press_any": ["Add header"]})
        self.assertEqual(found, {"pressed": None, "offered_none": ["Add header"]})
        self.assertEqual(session.pressed, [])

    def test_a_control_that_answers_no_press_is_passed_over(self):
        class Session:
            def __init__(self):
                self.pressed = []

            def targets(self, names=(), identities=(), prefixes=(), doing=None):
                return [
                    {"name": "The Tide", "rect": [0, 0, 10, 10], "pressable": False},
                    {"name": "Chapter 2", "rect": [0, 20, 10, 10], "pressable": True},
                ]

            def click_named(self, name, verb="activate"):
                self.pressed.append(name)
                return {"ok": {}}

        session = Session()
        found = self.walked(session).op({"press_any": ["The Tide", "Chapter 2"]})
        self.assertEqual(found, {"pressed": "Chapter 2"},
                         "a heading named where it stands is no press target")
        self.assertEqual(session.pressed, ["Chapter 2"])


class AStepThatListedItsControls(unittest.TestCase):
    """A step whose last op lists every control hands that look to the step's own end: the
    blank-window check and the controls it records read it instead of asking again."""

    class Session:
        def __init__(self, found):
            self.found = found
            self.asks = 0

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            self.asks += 1
            return self.found

    def walked(self, session):
        return walk.Walk({"tl": {"id": "so.tilo.notes"}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"), session=session)

    def test_a_targets_op_hands_its_look_to_the_step(self):
        session = self.Session([{"name": "Save", "rect": [0, 0, 10, 10]}])
        walked = self.walked(session)
        walked.op({"targets": True})
        self.assertEqual([t["name"] for t in walked.listed], ["Save"])

    def test_an_op_after_it_puts_the_look_back(self):
        session = self.Session([{"name": "Save", "rect": [0, 0, 10, 10]}])
        walked = self.walked(session)
        walked.op({"targets": True})
        walked.op({"must": ["Save"]})
        self.assertIsNone(walked.listed)


class AKindAStepNames(unittest.TestCase):
    """A tilolang app publishes its kinds under its package (`tl.so.tilo.feeds.Library`), and a
    step names the type as a person reads it: the same kind, and no other app's type of that
    name."""

    class Session:
        def __init__(self, rows):
            self.rows = rows

        def actions(self, query="", app=None):
            return self.rows

    row = {
        "app_id": "so.tilo.feeds",
        "action": {
            "address": {
                "resource": "tl.so.tilo.feeds.Library:1",
                "action": "add-subscription",
            },
            "resource_kind": "tl.so.tilo.feeds.Library",
        },
        "resource": {"kind": "tl.so.tilo.feeds.Library", "label": "Feeds"},
    }
    # Another app's type of the same name: a person's snippets library, not Feeds'.
    others = {
        "app_id": "so.tilo.snippets",
        "action": {
            "address": {
                "resource": "tl.so.tilo.snippets.Library:1",
                "action": "new-snippet",
            },
            "resource_kind": "tl.so.tilo.snippets.Library",
        },
        "resource": {"kind": "tl.so.tilo.snippets.Library", "label": "Snippets"},
    }

    def walked(self, rows):
        return walk.Walk({"tl": {"id": "so.tilo.feeds"}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"),
                         session=self.Session(rows))

    def test_the_type_a_person_reads_names_the_apps_own_kind(self):
        row = self.walked([self.row]).published_row(
            {"kind": "Library", "action": "add-subscription"})
        self.assertIsNotNone(row, "`Library` finds `tl.so.tilo.feeds.Library`")

    def test_the_packages_own_kind_names_it_too(self):
        row = self.walked([self.row]).published_row(
            {"kind": "tl.so.tilo.feeds.Library", "action": "add-subscription"})
        self.assertIsNotNone(row)

    def test_another_apps_type_of_that_name_is_no_row(self):
        self.assertIsNone(
            self.walked([self.others]).published_row(
                {"kind": "Library", "action": "new-snippet"}),
            "`Library` is the walked app's type, never another app's of the same name",
        )

    def test_another_type_is_no_row(self):
        self.assertIsNone(
            self.walked([self.row]).published_row(
                {"kind": "Reader", "action": "add-subscription"}),
            "a kind is one type, never a suffix of another's name",
        )


class AParameterThatPicksAResource(unittest.TestCase):
    """`{pick:param}` is the resource a row's parameter offers: the first candidate its kind
    lists, as a person takes the first device a menu offers. A parameter whose kind lists none
    is the step's finding, said whole."""

    class Session:
        def __init__(self, rows):
            self.rows = rows
            self.invoked = []

        def actions(self, query="", app=None):
            return self.rows

        def invoke_row(self, row, args=None):
            self.invoked.append(args)
            return {"value": None}

    row = {
        "app_id": "so.tilo.feeds",
        "action": {
            "address": {"resource": "tl:so.tilo.feeds:f1", "action": "send"},
            "resource_kind": "tl.so.tilo.feeds.Feed",
            "params": [
                {"name": "target",
                 "schema": {"pick": "resource",
                            "resource_kind": "tl.so.tilo.feeds.Device"}},
            ],
        },
        "resource": {"id": "tl:so.tilo.feeds:f1", "kind": "tl.so.tilo.feeds.Feed",
                     "label": "Feeds"},
    }
    device = {
        "app_id": "so.tilo.feeds",
        "resource": {"id": "tl:so.tilo.feeds:d1",
                     "kind": "tl.so.tilo.feeds.Device", "label": "phone"},
    }

    def use(self, rows):
        session = self.Session(rows)
        walked = walk.Walk({"tl": {"id": "so.tilo.feeds"}, "steps": []}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"), session=session)
        walked.op_use({"kind": "Feed", "app": "so.tilo.feeds", "action": "send",
                       "args": {"target": "{pick:target}"}})
        return session

    def test_the_first_resource_of_the_kind_is_passed(self):
        session = self.use([self.row, self.device])
        self.assertEqual(session.invoked, [{
            "target": {
                "app": "so.tilo.feeds",
                "kind": "tl.so.tilo.feeds.Device",
                "id": "tl:so.tilo.feeds:d1",
                "label": "phone",
            },
        }])

    def test_a_kind_with_no_candidate_is_the_steps_finding(self):
        with self.assertRaises(walk.Failed) as caught:
            self.use([self.row])
        self.assertIn("offers no tl.so.tilo.feeds.Device to pick", str(caught.exception))


class AThemeThatIsAlreadySet(unittest.TestCase):
    """A theme op is the person looking at what they had: asking for the theme already shown
    changes nothing, and only the other one switches the desktop."""

    class Session:
        def __init__(self, mode):
            self.mode = mode
            self.invoked = []

        def control(self, request):
            return {"answer": {"appearance": {"mode": self.mode}}}

        def invoke(self, provider, resource, action, arguments=None):
            self.invoked.append({"provider": provider, "resource": resource,
                                 "action": action, "arguments": arguments})

    def walked(self, session):
        return walk.Walk({"tl": {"id": "so.tilo.notes"}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"), session=session)

    def test_asking_for_the_theme_already_shown_switches_nothing(self):
        session = self.Session("light")
        self.walked(session).set_dark(False)
        self.assertEqual(session.invoked, [])

    def test_asking_for_the_other_theme_switches_it(self):
        session = self.Session("light")
        self.walked(session).set_dark(True)
        self.assertEqual(session.invoked, [{"provider": "tilo.settings",
                                            "resource": "settings/appearance",
                                            "action": "set-dark-mode",
                                            "arguments": {"on": True}}])


class AShellThemeShotWaitsForItsFrame(unittest.TestCase):
    """A walk of the shell has no window frames to count: it waits on the session's own
    presented-frame count for the frame that shows the theme it switched to, not on a timer."""

    class Session:
        def __init__(self, mode="light"):
            self.mode = mode
            self.frames = 0
            self.frames_read = 0
            self.invoked = []
            self.shot_at = None

        def control(self, request):
            if request["op"] == "settings":
                return {"answer": {"appearance": {"mode": self.mode}}}
            raise AssertionError(f"unexpected request {request}")

        def presented_frames(self):
            self.frames_read += 1
            self.frames += 1
            return self.frames

        def invoke(self, provider, resource, action, arguments=None):
            self.invoked.append(action)

        def snapshot(self, path):
            self.shot_at = Path(path).stem

    def walked(self, session):
        return walk.Walk({"tl": {"id": None}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"), session=session)

    def test_a_shell_theme_shot_waits_for_the_frame_after_the_switch(self):
        session = self.Session("light")
        self.walked(session).theme_shot("01-signed-in", True)
        self.assertEqual(session.invoked, ["set-dark-mode"])
        self.assertGreaterEqual(session.frames_read, 2)
        self.assertEqual(session.shot_at, "01-signed-in-dark")

    def test_a_theme_already_shown_waits_for_no_frame(self):
        session = self.Session("dark")
        self.walked(session).theme_shot("01-signed-in", True)
        self.assertEqual(session.invoked, [])
        self.assertEqual(session.frames_read, 0)
        self.assertEqual(session.shot_at, "01-signed-in-dark")


class AnAppThemeOpWaitsForTheDisplay(unittest.TestCase):
    """The display can present the new window before or after the walk observes its commit."""

    class Session:
        def __init__(self, mode="light", closed=False):
            self.mode = mode
            self.closed = closed
            self.frames = 1
            self.presented = 4
            self.presented_reads = []
            self.invoked = []

        def control(self, request):
            if request["op"] == "settings":
                return {"answer": {"appearance": {"mode": self.mode}},
                        "draws_dark": self.mode == "dark"}
            raise AssertionError(f"unexpected request {request}")

        def windows(self, app=None):
            if self.closed:
                return []
            return [{"app_id": app, "tab": 1, "frames": self.frames,
                     "rect": [0, 0, 800, 600], "active": True, "title": "Example"}]

        def presented_frames(self):
            self.presented += 1
            self.presented_reads.append(self.presented)
            return self.presented

        def invoke(self, provider, resource, action, arguments=None):
            self.invoked.append(action)
            # The window draws the theme it was told on its next frame.
            self.frames += 1

    def walked(self, session):
        return walk.Walk({"tl": {"id": "so.tilo.example"}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"), session=session)

    def test_the_op_waits_for_the_display_to_present_the_switch(self):
        session = self.Session("light")
        found = self.walked(session).op_theme(True)
        self.assertEqual(found["theme"], "dark")
        self.assertEqual(session.invoked, ["set-dark-mode"])
        self.assertGreaterEqual(len(session.presented_reads), 2,
                                "the window's frame, then the display's")

    def test_an_idle_display_can_present_the_only_frame_during_the_switch(self):
        session = self.Session()
        with mock.patch.object(session, "presented_frames", side_effect=lambda: session.frames), \
                mock.patch.object(walk.time, "sleep", side_effect=AssertionError("already shown")):
            self.walked(session).op_theme(True)
        self.assertEqual(session.invoked, ["set-dark-mode"])

    def test_a_theme_already_shown_presented_nothing_again(self):
        session = self.Session("dark")
        found = self.walked(session).op_theme(True)
        self.assertEqual(found["theme"], "dark")
        self.assertEqual(session.invoked, [])
        self.assertEqual(session.presented_reads, [])

    def test_a_window_the_walk_closed_waits_for_the_display_alone(self):
        session = self.Session("light", closed=True)
        found = self.walked(session).op_theme(True)
        self.assertEqual(found["theme"], "dark")
        self.assertEqual(session.invoked, ["set-dark-mode"])
        self.assertGreaterEqual(len(session.presented_reads), 2,
                                "the display presents the switch, and the shot reads it")


class SettingsThatNameNoMode(unittest.TestCase):
    """Settings that name no appearance mode leave the theme to the host: the walk holds its ops
    against what the shell draws, names the mode it asks for, and waits for a frame only when
    the shell changes."""

    class Session:
        def __init__(self, draws_dark):
            self.draws_dark = draws_dark
            self.mode = None
            self.frames = 0
            self.frames_read = 0
            self.invoked = []
            self.shot_at = None

        def control(self, request):
            if request["op"] == "settings":
                appearance = {"mode": self.mode} if self.mode else {}
                return {"answer": {"appearance": appearance}, "draws_dark": self.draws_dark}
            raise AssertionError(f"unexpected request {request}")

        def presented_frames(self):
            self.frames_read += 1
            return self.frames

        def invoke(self, provider, resource, action, arguments=None):
            self.invoked.append((action, arguments))
            self.mode = "dark" if arguments["on"] else "light"
            if self.draws_dark != arguments["on"]:
                self.draws_dark = arguments["on"]
                self.frames += 1

        def snapshot(self, path):
            self.shot_at = Path(path).stem

    def walked(self, session):
        return walk.Walk({"tl": {"id": None}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"), session=session)

    def test_the_theme_the_shell_already_draws_is_named_and_waits_for_no_frame(self):
        session = self.Session(draws_dark=True)
        walked = self.walked(session)
        walked.theme_shot("01-signed-in", True)
        self.assertEqual(session.invoked, [("set-dark-mode", {"on": True})])
        self.assertEqual(session.frames_read, 1)
        self.assertEqual(session.shot_at, "01-signed-in-dark")
        self.assertIs(walked.dark, True)

    def test_the_other_theme_is_named_and_waits_for_the_shell_to_draw_it(self):
        session = self.Session(draws_dark=True)
        walked = self.walked(session)
        self.assertEqual(walked.op_theme(False), {"theme": "light"})
        self.assertEqual(session.invoked, [("set-dark-mode", {"on": False})])
        self.assertIs(session.draws_dark, False)
        self.assertGreaterEqual(session.frames_read, 2)
        walked.op_theme(False)
        self.assertEqual(len(session.invoked), 1)


class AWindowThatShowsNothing(unittest.TestCase):
    """A step leaves the app's window open: it has to show the app. A window that draws only
    its bar is a blank window, which no wait on a word of the app catches where the step's
    own state still draws the words it waited for."""

    class Session:
        def __init__(self, windows, targets):
            self.found = targets
            self.listed = windows
            self.asks = 0

        def windows(self, app=None):
            return self.listed

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            self.asks += 1
            if not (names or identities or prefixes or doing is not None):
                return self.found
            return [t for t in self.found
                    if t.get("name") in names
                    or t.get("identity") in identities
                    or any(str(t.get("name") or "").startswith(p) for p in prefixes)
                    or (doing is not None
                        and (t.get("identity") or "").rsplit("\x1f", 1)[-1] == doing)]

    def walked(self, targets):
        session = self.Session(
            [{"app_id": "so.tilo.weather", "rect": [0, 64, 640, 500], "frames": 3,
              # The window the walk reads is the one in front: a window on a strip behind it
              # is drawn in that strip's band and is not read at all.
              "active": True}],
            targets)
        return walk.Walk({"tl": {"id": "so.tilo.weather"}, "steps": []}, "tl",
                         Path("/nonexistent"), Path("/nonexistent"), session=session)

    def test_a_window_showing_only_its_bar_is_a_blank_window(self):
        with self.assertRaisesRegex(walk.Failed, "blank window"):
            self.walked([{"name": "Close", "rect": [608, 64, 28, 28]}]).require_shown()

    def test_a_window_that_draws_the_app_is_not_blank(self):
        self.walked([{"name": "Add place", "rect": [16, 140, 90, 32]}]).require_shown()

    def test_a_window_that_is_not_open_is_nothing_to_check(self):
        walked = self.walked([])
        walked.session.listed = []
        walked.require_shown()

    def test_a_step_that_read_the_surface_does_not_read_it_again(self):
        walked = self.walked([{"name": "Add place", "rect": [16, 140, 90, 32]}])
        walked.require_shown(walked.session.found)
        self.assertEqual(walked.session.asks, 0)


class CountingNotes(unittest.TestCase):
    def test_a_tilolang_read_counts_with_the_count_it_gives(self):
        read = {"fields": {"notes": {"count": 2, "items": [
            {"type": "tl.so.tilo.notes.Note", "title": "a"},
            {"type": "tl.so.tilo.notes.Note", "title": "b"}]}}}
        self.assertEqual(walk.notes_held(read), 2)

    def test_a_native_read_counts_the_pages_it_lists(self):
        read = {"fields": {"pages": {"items": [
            {"type": "Page", "title": "one"}, {"type": "Page", "title": "two"},
            {"type": "Page", "title": "three"}]}}}
        self.assertEqual(walk.notes_held(read), 3)

    def test_a_notebook_of_no_notes_counts_none(self):
        self.assertEqual(walk.notes_held({"fields": {"notes": {"count": 0, "items": []}}}), 0)

    def test_a_read_with_no_notes_listed_counts_nothing_it_does_not_see(self):
        self.assertIsNone(walk.notes_held({"fields": {"title": "Notes"}}))


class ReadingWhatAnAppHolds(unittest.TestCase):
    def test_the_words_a_person_made_are_in_the_read(self):
        read = {"fields": {"messages": {"items": [{"body": "Hello team"}]}}}
        self.assertEqual(walk.held_in(read, ["Hello team"]), [])

    def test_the_read_names_what_it_does_not_hold(self):
        read = {"fields": {"messages": {"items": [{"body": "Hello team"}]}}}
        self.assertEqual(walk.held_in(read, ["Hello team", "Find the number"]),
                         ["Find the number"])

    def test_a_read_answer_that_names_no_words_is_missing_them(self):
        self.assertEqual(walk.held_in(None, ["Buy milk"]), ["Buy milk"])


class HoldingWhatTheLastKeyPutDown(unittest.TestCase):
    """A loaded device answers late: the Enter that puts the last task down waits in the
    window behind the app's answer to the one before it, while the field already shows the
    words it will put down. `holds` holds each record the app's reads name, at the revision
    read before them, and asks the reads again when one answers at another revision; only a
    change ends the wait, and a wait no change ends fails naming what the reads lacked."""

    TASKS = "so.tilo.tasks"
    WANTED = ["Buy milk", "Call the landlord", "Ship the release"]

    class Session:
        """Tasks' one read over its root record, held the way the session holds a read: one
        whose record is already at another revision than `after` answers at once, and one at
        `after` waits for a write. Each held read waiting lets the next of `deliveries` land
        (an app's write: Tasks' puts the last task down and moves its record); with none left
        it waits until the walk closes it. `early` lands Tasks' write just after a read the
        walk asks once it has the record's revision, before the walk holds it."""

        def __init__(self, deliveries=(), early=False):
            self.deliveries = list(deliveries)
            self.early = early
            self.titles = ["Buy milk", "Call the landlord"]
            self.revision = 1
            self.revision_read = False
            self.held: list = []
            self.changed = threading.Condition()

        def land(self, app):
            with self.changed:
                if app == HoldingWhatTheLastKeyPutDown.TASKS:
                    self.titles.append("Ship the release")
                    self.revision += 1
                self.changed.notify_all()

        def state_dump(self):
            return {"workspace_tree": {"active": "home"},
                    "held_workspaces": [{"workspace": "home"}]}

        def actions(self, query="", app=None):
            return [{"app_id": HoldingWhatTheLastKeyPutDown.TASKS, "provider": "tl",
                     "action": {"address": {"resource": "tl:so.tilo.tasks:root",
                                            "action": "read"}}}]

        def invoke_row(self, row, args=None):
            answer = {"Completed": {"output": {"value": {
                "fields": {"items": {"items": [{"title": t} for t in self.titles]}}}}}}
            if self.early and self.revision_read:
                self.early = False
                self.land(HoldingWhatTheLastKeyPutDown.TASKS)
            return answer

        def record(self, workspace, app, record_id):
            assert (workspace, app, record_id) == ("home", HoldingWhatTheLastKeyPutDown.TASKS,
                                                   "root")
            self.revision_read = True
            return {"revision": str(self.revision), "records": []}

        def hold_record(self, workspace, app, record_id, after, wait_ms):
            session = self

            class Held:
                closed = False

                def answer(self):
                    with session.changed:
                        while str(session.revision) == after and not self.closed:
                            if session.deliveries:
                                session.land(session.deliveries.pop(0))
                            else:
                                session.changed.wait()
                        if self.closed:
                            raise OSError("the walk closed the held read")
                        return {"revision": str(session.revision), "records": []}

                def close(self):
                    with session.changed:
                        self.closed = True
                        session.changed.notify_all()

            held = Held()
            self.held.append((after, wait_ms, held))
            return held

    def walker(self, session):
        spec = {"tl": {"id": self.TASKS}}
        return walk.Walk(spec, "tl", Path("/nonexistent-out"), Path("/nonexistent-state"),
                         session=session)

    def test_the_last_task_is_held_once_its_write_lands(self):
        session = self.Session(["so.tilo.notes", self.TASKS])
        found = self.walker(session).op_holds(self.WANTED)
        self.assertEqual(found["holds"], self.WANTED)
        self.assertEqual(found["changes"], 1, "the Notes write does not move Tasks' record")
        self.assertEqual([after for after, _, _ in session.held], ["1"])
        self.assertTrue(all(held.closed for _, _, held in session.held))

    def test_a_write_before_the_hold_answers_it_at_once(self):
        session = self.Session(early=True)
        found = self.walker(session).op_holds(self.WANTED)
        self.assertEqual(found["holds"], self.WANTED)
        self.assertEqual(found["changes"], 1)
        self.assertEqual([after for after, _, _ in session.held], ["1"])
        self.assertEqual(session.revision, 2)

    def test_a_task_that_never_lands_is_the_finding(self):
        session = self.Session(["so.tilo.notes"])
        # The step's patience is the walk's, and this one waits no longer than it must: cut it
        # as a step after a failed one is cut.
        with mock.patch.object(walk, "patience", lambda seconds: min(seconds, 0.2)):
            with self.assertRaises(walk.Failed) as failed:
                self.walker(session).op_holds(["Ship the release"])
        self.assertIn("0 changes to its records came", str(failed.exception))
        self.assertIn("does not hold ['Ship the release']", str(failed.exception))
        self.assertTrue(all(held.closed for _, _, held in session.held), "every hold is closed")
        self.assertLessEqual(max(wait for _, wait, _ in session.held), 200,
                             "no hold outlives the step's bound")

    def test_reads_that_name_a_new_record_each_time_fail_at_the_bound(self):
        session = self.Session()
        named = iter(range(1_000_000))
        session.invoke_row = lambda row, args=None: {"Completed": {"output": {"value": {
            "draft": f"tl:{self.TASKS}:draft-{next(named)}"}}}}
        session.record = lambda workspace, app, record_id: {"revision": "1", "records": []}
        with mock.patch.object(walk, "patience", lambda seconds: min(seconds, 0.2)):
            with self.assertRaises(walk.Failed) as failed:
                self.walker(session).op_holds(["Ship the release"])
        self.assertIn("named records not yet read", str(failed.exception))
        self.assertEqual(session.held, [], "nothing is held")

    def test_reads_that_name_no_record_fail_at_once(self):
        session = self.Session()
        session.actions = lambda query="", app=None: [{
            "app_id": self.TASKS, "provider": "tl",
            "action": {"address": {"resource": "tasks", "action": "read"}}}]
        with self.assertRaises(walk.Failed) as failed:
            self.walker(session).op_holds(["Ship the release"])
        self.assertIn("none names a record", str(failed.exception))
        self.assertEqual(session.held, [], "nothing is held")

    def test_a_malformed_answer_fails_the_step_with_its_cause(self):
        session = self.Session()
        held = session.hold_record

        def malformed(*args):
            line = held(*args)
            line.answer = lambda: {"no revision": True}["revision"]
            return line

        session.hold_record = malformed
        with self.assertRaises(walk.Failed) as failed:
            self.walker(session).op_holds(["Ship the release"])
        self.assertIn("'revision'", str(failed.exception))
        self.assertTrue(all(held.closed for _, _, held in session.held), "every hold is closed")


class OpsOnAnotherDevice(unittest.TestCase):
    """Every op runs on the walk's first device unless it, or its step, names another: the
    one place a device is picked is `Walk.op`, which hands the op that device's session."""

    class Session:
        def __init__(self, name, targets=()):
            self.name = name
            self.found = [{"name": n, "rect": [0, 0, 10, 10]} for n in targets]
            self.state = Path("/nonexistent") / name

        def targets(self, names=(), identities=(), prefixes=(), doing=None):
            if not (names or identities or prefixes or doing is not None):
                return self.found
            return [t for t in self.found
                    if t.get("name") in names
                    or t.get("identity") in identities
                    or any(str(t.get("name") or "").startswith(p) for p in prefixes)
                    or (doing is not None
                        and (t.get("identity") or "").rsplit("\x1f", 1)[-1] == doing)]

    def walk_of(self, spec=None):
        laptop = self.Session("laptop", ["Files"])
        phone = self.Session("phone", ["Accept"])
        spec = spec or {"devices": ["laptop", "phone"], "rust": {}, "steps": []}
        devices = walk.Devices("laptop", laptop)
        devices.order.append("phone")
        devices.sessions["phone"] = phone
        return walk.Walk(spec, "rust", Path("/nonexistent"), Path("/nonexistent"),
                         session=laptop, devices=devices), laptop, phone

    def test_an_op_runs_on_the_first_device_unless_it_names_another(self):
        walked, laptop, _phone = self.walk_of()
        self.assertEqual(walked.op({"must": ["Files"]})["saw"], ["Files"])
        self.assertEqual(walked.op({"on": "phone", "must": ["Accept"]})["saw"], ["Accept"])
        with self.assertRaises(walk.Failed):
            walked.op({"on": "phone", "must": {"see": ["Files"], "within": 0}})
        self.assertIs(walked.session, laptop)

    def test_the_first_device_is_the_walk_s_own_and_the_rest_are_further(self):
        walked, laptop, phone = self.walk_of()
        self.assertEqual(walked.devices.first, "laptop")
        self.assertEqual(walked.devices.further(), ["phone"])
        self.assertIs(walked.devices.session(None), laptop)
        self.assertIs(walked.devices.session("phone"), phone)

    def test_a_step_on_a_device_runs_each_op_there_unless_one_names_the_first(self):
        walked, laptop, _phone = self.walk_of()
        walked.step_on = "phone"
        self.assertEqual(walked.op({"must": ["Accept"]})["saw"], ["Accept"])
        self.assertEqual(walked.op({"on": "laptop", "must": ["Files"]})["saw"], ["Files"])
        self.assertIs(walked.session, laptop)

    def test_each_device_keeps_its_own_theme(self):
        walked, _laptop, _phone = self.walk_of()
        walked.dark = False

        def turns():
            self.assertIsNone(walked.dark)
            walked.dark = True

        walked.on_device("phone", turns)
        self.assertIs(walked.dark, False)
        walked.on_device("phone", lambda: self.assertIs(walked.dark, True))

    def test_a_device_the_walk_has_not_is_refused_by_name(self):
        walked, laptop, _phone = self.walk_of()
        with self.assertRaisesRegex(walk.Failed, "tablet"):
            walked.op({"on": "tablet", "must": ["Files"]})
        self.assertIs(walked.session, laptop)
        alone = walk.Walk({"rust": {}, "steps": []}, "rust", Path("/nonexistent"),
                          Path("/nonexistent"), session=laptop)
        with self.assertRaisesRegex(walk.Failed, "names no devices"):
            alone.op({"on": "phone", "must": ["Files"]})

    def test_a_device_starts_with_its_version_s_arguments_then_its_own(self):
        spec = {"devices": [{"name": "laptop", "session_args": ["--output", "B=1280x720"]},
                            "phone"],
                "rust": {}, "tl": {"session_args": ["--seed-apps"]}}
        self.assertEqual(walk.session_args_of(spec, "tl"),
                         ["--seed-apps", "--output", "B=1280x720"])
        self.assertEqual(walk.session_args_of(spec, "tl", "phone"), ["--seed-apps"])
        self.assertIsNone(walk.session_args_of(spec, "rust", "phone"))
        self.assertEqual(walk.devices_of({"rust": {}}), [{"name": ""}])


class SwitchingADeviceOff(unittest.TestCase):
    """A walk can switch off another of the person's devices, as closing that computer does, so a
    model it served reads offline from the one that stays. The first device is the walk's own and
    never goes, and a walk of one device has nothing to switch off."""

    class Session:
        def __init__(self):
            self.stopped = False

        def stop(self):
            self.stopped = True

    def devices(self):
        devices = walk.Devices("laptop", self.Session())
        phone = self.Session()
        devices.order.append("phone")
        devices.sessions["phone"] = phone
        return devices, phone

    def test_hanging_up_ends_that_devices_session_and_leaves_the_first(self):
        devices, phone = self.devices()
        devices.hang_up("phone")
        self.assertTrue(phone.stopped)
        self.assertEqual(devices.order, ["laptop"])
        self.assertEqual(devices.further(), [])

    def test_the_first_device_is_the_one_that_stays(self):
        devices, _phone = self.devices()
        with self.assertRaises(walk.Failed):
            devices.hang_up("laptop")

    def test_a_device_the_walk_has_not_is_refused_by_name(self):
        devices, _phone = self.devices()
        with self.assertRaises(walk.Failed):
            devices.hang_up("tablet")

    def test_the_op_switches_off_a_device_the_walk_has(self):
        devices, phone = self.devices()
        walked = walk.Walk({"devices": ["laptop", "phone"], "tl": {}}, "tl",
                           Path("/nonexistent"), Path("/nonexistent"),
                           session=devices.sessions["laptop"], devices=devices)
        self.assertEqual(walked.op({"hang_up": "phone"}), {"hung_up": "phone"})
        self.assertTrue(phone.stopped)

    def test_a_walk_of_one_device_has_none_to_switch_off(self):
        alone = walk.Walk({"tl": {}}, "tl", Path("/nonexistent"), Path("/nonexistent"),
                          session=self.Session())
        with self.assertRaises(walk.Failed):
            alone.op({"hang_up": "phone"})


class WaitingForAnotherAppsActions(unittest.TestCase):
    """`wait_for: {"actions": {"app": ...}}` holds a step to the actions another app
    publishes. A window the shell restored beside the walk's own app is alive only
    when its app publishes them: a dead one publishes nothing, and a step that says
    it is alive must fail rather than pass on the walk's own app."""

    class Session:
        def __init__(self, rows):
            self.rows = rows

        def actions(self, query="", app=None):
            return self.rows

    @staticmethod
    def row(app, operation):
        return {"app_id": app,
                "action": {"address": {"resource": f"tl.{app}.Root", "action": operation}}}

    def walk_of(self, session):
        spec = {"rust": {"id": "so.tilo.calendar"}, "steps": []}
        return walk.Walk(spec, "rust", Path("/nonexistent"), Path("/nonexistent"),
                         session=session)

    def test_the_actions_counted_are_the_named_apps_and_not_the_walks_own(self):
        calendar = self.walk_of(self.Session([self.row("so.tilo.calendar", "new_event")]))
        self.assertEqual(calendar.op({"wait_for": "actions"}), {"actions": 1})

        restored = self.walk_of(self.Session([
            self.row("so.tilo.calendar", "new_event"),
            self.row("so.tilo.mail", "new_draft")]))
        self.assertEqual(
            restored.op({"wait_for": {"actions": {"app": "so.tilo.mail"}}}),
            {"actions": 1})

    def test_an_app_that_publishes_no_action_fails_the_step(self):
        calendar = self.walk_of(self.Session([self.row("so.tilo.calendar", "new_event")]))
        with self.assertRaisesRegex(walk.Failed, "so.tilo.mail to publish its actions"):
            calendar.op({"wait_for": {"actions": {"app": "so.tilo.mail", "within": 0.05}}})
        # A row that names the app but runs nothing is no action it publishes.
        listed_only = self.walk_of(self.Session([{"app_id": "so.tilo.mail", "action": None}]))
        with self.assertRaisesRegex(walk.Failed, "so.tilo.mail to publish its actions"):
            listed_only.op({"wait_for": {"actions": {"app": "so.tilo.mail", "within": 0.05}}})

    def test_the_launchers_open_row_is_not_the_app_publishing(self):
        launcher = {"app_id": "so.tilo.calendar",
                    "action": {"address": {"resource": "app.so.tilo.calendar",
                                           "action": "open"}}}
        starting = self.walk_of(self.Session([launcher]))
        with self.assertRaisesRegex(walk.Failed, "so.tilo.calendar to publish its actions"):
            starting.op({"wait_for": {"actions": {"app": "so.tilo.calendar", "within": 0.05}}})
        running = self.walk_of(self.Session([launcher, self.row("so.tilo.calendar", "new_event")]))
        self.assertEqual(running.op({"wait_for": "actions"}), {"actions": 1})


class KeepingWhatAnAnswerSaid(unittest.TestCase):
    ANSWER = {"devices": [{"label": "laptop", "id": "a1"}, {"label": "phone", "id": "b2"}],
              "layout": {"revision": 7, "displays": [{"rect": [0, 0, 1920, 1080]}]}}

    def test_a_path_reads_keys_places_and_the_entry_a_field_names(self):
        self.assertEqual(walk.at_path(self.ANSWER, "layout.revision"), 7)
        self.assertEqual(walk.at_path(self.ANSWER, "layout.displays.0.rect"), [0, 0, 1920, 1080])
        self.assertEqual(walk.at_path(self.ANSWER, "devices[label=phone].id"), "b2")
        self.assertEqual(walk.at_path(self.ANSWER, "devices#len"), 2)

    def test_a_place_the_answer_lacks_is_none(self):
        self.assertIsNone(walk.at_path(self.ANSWER, "devices[label=tablet].id"))
        self.assertIsNone(walk.at_path(self.ANSWER, "layout.displays.3"))
        self.assertIsNone(walk.at_path(self.ANSWER, "layout.revision.x"))

    def test_a_kept_value_fills_args_keeping_its_type_when_alone(self):
        kept = {"rev": 7, "phone": "b2"}
        self.assertEqual(walk.filled({"revision": "{rev}", "display": "{phone}/edid",
                                      "xs": ["{rev}"]}, kept),
                         {"revision": 7, "display": "b2/edid", "xs": [7]})


class PickingWhatAnActionOffers(unittest.TestCase):
    def test_the_first_answer_offered_per_parameter(self):
        row = {"action": {"params": [
            {"name": "destination", "schema": {"type": "string", "enum": ["a1", "b2"]}},
            {"name": "mode", "schema": {"oneOf": [{"const": "copy"}, {"const": "move"}]}},
            {"name": "note", "schema": {"type": "string"}}]}}
        self.assertEqual(walk.choices_of(row), {"destination": "a1", "mode": "copy"})

    def test_a_parameter_whose_choices_the_action_names_is_read_by_them(self):
        # The catalogue carries what an action offers as the parameter's `choices` (a nearby
        # device's handle, each with the words it reads by), not only in its schema.
        row = {"action": {"params": [
            {"name": "target", "choices": ["0a1b", "0c2d"],
             "schema": {"type": "string"}}]}}
        self.assertEqual(walk.choices_of(row), {"target": "0a1b"})


class AValuePerVersion(unittest.TestCase):
    def test_a_value_both_versions_share_is_itself(self):
        self.assertEqual(walk.pick("Trip", "tl"), "Trip")

    def test_a_value_named_per_version_is_that_version_s(self):
        self.assertEqual(walk.pick({"rust": "new-note", "tl": "v7cub7aw\x1fqymo5lg2"}, "tl"),
                         "v7cub7aw\x1fqymo5lg2")

    def test_a_value_one_version_has_no_answer_for_is_refused(self):
        with self.assertRaises(walk.Failed):
            walk.pick({"rust": "new-note"}, "tl")


class ReadingAnAnswer(unittest.TestCase):
    def test_a_dotted_path_reads_through_dicts_and_lists(self):
        answer = {"theme": "dark", "fonts": {"faces": ["a", "b"]}, "rows": [{"id": 7}]}
        self.assertEqual(walk.at_path(answer, "theme"), "dark")
        self.assertEqual(walk.at_path(answer, "fonts.faces.1"), "b")
        self.assertEqual(walk.at_path(answer, "rows.0.id"), 7)

    def test_a_len_path_counts_what_it_lists(self):
        self.assertEqual(walk.at_path({"rows": [1, 2, 3]}, "rows#len"), 3)
        self.assertEqual(walk.at_path({"rows": []}, "rows#len"), 0)

    def test_a_path_that_is_not_there_reads_none(self):
        self.assertIsNone(walk.at_path({"theme": "dark"}, "mode"))
        self.assertIsNone(walk.at_path({"theme": "dark"}, "theme.deeper"))
        self.assertIsNone(walk.at_path("dark", "theme"))


class HoldingAReadToWhatWasChosen(unittest.TestCase):
    """A read's answer is the app's own: a walk holds the choices a person made
    to the paths that carry them, or to words in a document it reads."""

    class Session:
        def windows(self, app=None):
            return []

        def invoke(self, provider, resource, action, args=None):
            return {"Completed": {"output": {"value": {
                "theme": "dusk", "mode": "dark", "rows": [{"title": "a"}]}}}}

    def walker(self, session=None):
        spec = {"rust": {"id": "so.tilo.settings"}}
        return walk.Walk(spec, "rust", Path("/nonexistent-out"), Path("/nonexistent-state"),
                         session=session or self.Session())

    def test_a_read_of_the_resource_that_offers_an_action(self):
        class Session(self.Session):
            def actions(self, app=None):
                return [{"app_id": app, "action": {"address": {
                    "resource": resource, "action": action}}}
                    for resource, action in [("preferences", "read"), ("session", "read"),
                                             ("session", "inspect_session")]]

            def invoke_row(self, row):
                return {"Completed": {"output": {"value": {
                    "name": walk.address(row)[0]}}}}

        self.walker(Session()).op_read({
            "record": {"app": "so.tilo.terminal", "with_action": "inspect_session"},
            "is": {"name": "session"}})

    def test_the_paths_named_read_what_was_chosen(self):
        found = self.walker().op_read({"do": ["so.tilo.settings", "settings.root",
                                              "inspect-appearance"],
                                       "is": {"theme": "dusk", "mode": "dark",
                                              "rows#len": 1}})
        self.assertEqual(found["is"], {"theme": "dusk", "mode": "dark", "rows#len": 1})

    def test_an_answer_that_reads_something_else_is_the_finding(self):
        with self.assertRaises(walk.Failed):
            self.walker().op_read({"do": ["so.tilo.settings", "settings.root",
                                          "inspect-appearance"],
                                   "is": {"mode": "light"}})

    def test_words_in_the_whole_answer_hold_a_document_read(self):
        found = self.walker().op_read({"do": ["so.tilo.calendar", "calendar.calendar", "read"],
                                       "contains": "dusk"})
        self.assertEqual(found["contains"], "dusk")
        with self.assertRaises(walk.Failed):
            self.walker().op_read({"do": ["so.tilo.calendar", "calendar.calendar", "read"],
                                   "contains": "Walks walk"})

    def at(self, text):
        class Session(self.Session):
            def invoke(self, provider, resource, action, args=None):
                return {"Completed": {"output": {"value": {"at": text}}}}

        return self.walker(Session())

    def test_a_time_written_within_the_seconds_named_holds(self):
        now = datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z")
        found = self.at(now).op_read({"do": ["so.tilo.discord", "accounts", "read"],
                                      "fresh": {"at": 60}})
        self.assertEqual(found["fresh"], {"at": 60})

    def test_a_time_left_from_before_the_run_is_the_finding(self):
        before = (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(hours=2))
        with self.assertRaises(walk.Failed):
            self.at(before.isoformat()).op_read({"do": ["so.tilo.discord", "accounts", "read"],
                                                 "fresh": {"at": 60}})

    def test_a_place_that_is_no_time_is_the_finding(self):
        with self.assertRaises(walk.Failed):
            self.at("yesterday").op_read({"do": ["so.tilo.discord", "accounts", "read"],
                                          "fresh": {"at": 60}})
    def test_a_read_that_answers_a_time_alone_holds_it(self):
        now = datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z")

        class Session(self.Session):
            def invoke(self, provider, resource, action, args=None):
                return {"Completed": {"output": {"value": now}}}

        found = self.walker(Session()).op_read({"do": ["so.tilo.discord", "accounts",
                                                       "bridge_last"],
                                                "fresh": {"": 60}})
        self.assertEqual(found["fresh"], {"": 60})



class KeepingWhatAnExactCallMade(unittest.TestCase):
    """A provider the person adds at an exact address is named by the id the
    run gave it, and a later call names it by that."""

    class Session:
        def __init__(self):
            self.calls = []

        def invoke(self, provider, resource, action, args=None):
            self.calls.append((provider, resource, action, args))
            return {"Completed": {"output": {"value": {"id": "provider-7"}}}}

    def test_a_later_call_names_what_an_earlier_one_made(self):
        session = self.Session()
        walker = walk.Walk({"rust": {"id": "so.tilo.settings"}}, "rust",
                           Path("/nonexistent-out"), Path("/nonexistent-state"),
                           session=session)
        walker.op_do({"do": ["tilo.models", "models", "add-provider", {"name": "Fake"}],
                      "as": "provider"})
        walker.op_do(["tilo.models", "models", "set-key",
                      {"provider": {"served": "provider.id"}, "key": "sk"}])
        self.assertEqual(session.calls[1],
                         ("tilo.models", "models", "set-key",
                          {"provider": "provider-7", "key": "sk"}))


class CountingAnOpenWindowsFrames(unittest.TestCase):
    """A choice reaches an app that is already open on its next frame; a window
    that keeps its old frame is a person looking at what did not change."""

    class Session:
        def __init__(self, app_id="so.tilo.settings"):
            self.app_id = app_id
            self.drawn = 4

        def windows(self, app=None):
            if app is not None and app != self.app_id:
                return []
            return [{"app_id": self.app_id, "frames": self.drawn}]

    def walker(self, session):
        spec = {"rust": {"id": "so.tilo.settings"}}
        return walk.Walk(spec, "rust", Path("/nonexistent-out"), Path("/nonexistent-state"),
                         session=session)

    def briefly(self):
        """The walk's waits cut to a tenth of a second: nothing in this test can
        take the twenty a window has to draw again."""
        original = walk.until_value
        walk.until_value = lambda what, check, deadline=30.0, step=0.1: original(
            what, check, 0.3, 0.02)
        return original

    def test_two_calls_report_the_frames_and_whether_the_window_drew_again(self):
        session = self.Session()
        walker = self.walker(session)
        self.assertEqual(walker.op_window_frames(True), {"frames": 4})
        session.drawn = 5
        self.assertEqual(walker.op_window_frames(True), {"frames": 5, "drew_again": True})

    def test_a_window_that_does_not_draw_again_is_the_finding(self):
        session = self.Session()
        walker = self.walker(session)
        walker.op_window_frames(True)
        original = self.briefly()
        try:
            with self.assertRaises(walk.Failed):
                walker.op_window_frames(True)
        finally:
            walk.until_value = original

    def test_a_window_that_is_not_open_cannot_be_counted(self):
        with self.assertRaises(walk.Failed):
            self.walker(self.Session(app_id="so.tilo.notes")).op_window_frames(True)


class FindingAnAction(unittest.TestCase):
    ROWS = [
        {"provider": "so.tilo.session", "app_id": "so.tilo.session",
         "action": {"address": {"resource": "desktop:chrome", "action": "new-strip"}}},
        {"provider": "workspace:w1", "app_id": "so.tilo.shortcuts",
         "action": {"address": {"resource": "shortcuts", "action": "create"}}},
        {"provider": "workspace:w1", "app_id": "so.tilo.shortcuts",
         "resource": {"id": "app.shortcuts"}},
    ]

    def test_the_row_is_found_by_what_it_does_not_by_who_lists_it(self):
        found = walk.row_for(self.ROWS, "shortcuts", "create")
        self.assertEqual(found["provider"], "workspace:w1")

    def test_a_resource_row_with_no_action_is_not_an_action(self):
        self.assertIsNone(walk.row_for(self.ROWS, "app.shortcuts", "open"))

    def test_an_action_the_desktop_does_not_list_is_none(self):
        self.assertIsNone(walk.row_for(self.ROWS, "shortcuts", "delete"))

    def test_a_kind_finds_a_row_whose_id_the_run_minted(self):
        rows = [{"provider": "so.tilo.session",
                 "resource": {"id": "tl:so.tilo.shell:root-7ea1", "kind": "tl.so.tilo.shell.Viewing"},
                 "action": {"address": {"resource": "tl:so.tilo.shell:root-7ea1",
                                        "action": "show_style"}}}]
        found = walk.row_for(rows, "tl.so.tilo.shell.Viewing", "show_style",
                             kind="tl.so.tilo.shell.Viewing")
        self.assertEqual(found["resource"]["id"], "tl:so.tilo.shell:root-7ea1")


class ReadingAProvidersAddresses(unittest.TestCase):
    def test_each_printed_address_is_named_by_its_line(self):
        said = ("OPENAI_ISSUER=http://127.0.0.1:9/auth\n"
                "CHATGPT_BACKEND=http://127.0.0.1:9/backend-api/codex\n"
                "OPENAI_API=http://127.0.0.1:9/openai/v1\n"
                "ANTHROPIC_API=http://127.0.0.1:9/anthropic/v1\n")
        self.assertEqual(walk.provider_addresses(said), {
            "openai-issuer": "http://127.0.0.1:9/auth",
            "chatgpt-backend": "http://127.0.0.1:9/backend-api/codex",
            "openai-api": "http://127.0.0.1:9/openai/v1",
            "anthropic-api": "http://127.0.0.1:9/anthropic/v1",
        })


class NamingWhatTheRunMade(unittest.TestCase):
    def test_a_served_value_is_what_the_run_answered_under_that_name(self):
        served = {"provider": {"id": "6d0f"}, "openai-api": "http://127.0.0.1:9/openai/v1"}
        self.assertEqual(walk.resolved(served, {"served": "provider.id"}), "6d0f")

    def test_a_step_s_value_is_resolved_all_the_way_down(self):
        served = {"provider": {"id": "6d0f"}}
        value = {"provider": {"served": "provider.id"}, "names": ["a", {"served": "provider.id"}]}
        self.assertEqual(walk.resolved(served, value),
                         {"provider": "6d0f", "names": ["a", "6d0f"]})

    def test_a_name_the_run_never_answered_is_a_step_s_failure(self):
        with self.assertRaises(walk.Failed):
            walk.resolved({}, {"served": "provider.id"})


class CountingControls(unittest.TestCase):
    TARGETS = [{"name": "Strips", "rect": [0, 0, 80, 24]},
               {"name": "Strips", "rect": [0, 24, 80, 24]},
               {"name": "Settings for Strips", "rect": [0, 48, 80, 24]},
               {"name": "note-7f3a", "identity": "k7f\x1fdpj7scfe", "rect": [0, 0, 200, 24]}]

    def test_a_name_counts_the_controls_drawn_with_it(self):
        self.assertEqual(sum(walk.matches(t, "Strips") for t in self.TARGETS), 2)

    def test_a_prefix_counts_the_rows_named_by_an_id(self):
        self.assertEqual(sum(walk.matches(t, {"prefix": "note-"}) for t in self.TARGETS), 1)

    def test_an_identity_or_what_a_control_does_names_one(self):
        self.assertTrue(walk.matches(self.TARGETS[3], "k7f\x1fdpj7scfe"))
        self.assertTrue(walk.matches(self.TARGETS[3], {"doing": "dpj7scfe"}))


class ServingAPageAndAPicture(unittest.TestCase):
    """What the Browser and Photos walks need from the machine itself: a page on
    this machine's loopback, because a browser refuses a file path, and a real
    picture, because a photograph is not a text file."""

    def walk(self, out):
        return walk.Walk({"app": "browser", "rust": {"id": "so.tilo.browser"}},
                         "rust", out, out / "state")

    def test_a_page_is_served_on_this_machine_s_loopback(self):
        import tempfile
        import urllib.request
        out = Path(tempfile.mkdtemp(prefix="app-walk-pages-"))
        w = self.walk(out)
        try:
            served = w.op_serve({"pages": {"dir": "crates/engines/chromium-host/test-pages",
                                            "page": "links.html"}})
            body = urllib.request.urlopen(served["pages"], timeout=10).read().decode()
            self.assertIn("Second section", body)
            self.assertEqual(w.served["pages"], served["pages"])
        finally:
            w.stop_services()

    def test_the_picture_a_photograph_walk_imports_is_a_png(self):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-image-"))
        found = self.walk(out).op_image({"name": "beach.png"})
        self.assertTrue(found["image"].endswith("beach.png"))
        self.assertTrue(Path(found["image"]).read_bytes().startswith(b"\x89PNG"))


class AnOpensAnswerWaitsForTheAppItNamed(unittest.TestCase):
    """A walk's `open` op that answers a question waits for the window of the app it named. A
    walk that opens every app (capabilities) names no app of its own, so waiting for `self.v`'s
    window would wait for one that never comes."""

    class Session(AnsweringCalls.Session):
        """The ordinary open, invocation reading, shell control and app window."""
        def __init__(self, app="so.tilo.browser", name="Browser"):
            super().__init__()
            self.opened, self.window_reads, self.presses = [], [], []
            self.app = app
            self.offer = {"provider": "workspace:here", "app_id": app,
                          "resource": {"id": f"app.{app}", "kind": "applications.app"},
                          "action": {"address": {"resource": f"app.{app}", "action": "open"},
                                     "contract": {"availability": {"state": "available"}}}}
            self.offers = [self.offer]
            self.question = AnsweringCalls.call(
                "question", "session.asks#answer", {"program": {"app_id": app, "name": name}},
                words=f"{name} wants to use the internet", verb="Allow", name="Allow")
            self.question["action"] = f"app.network:here:{app}#answer"
            self.after = [[self.question]]
            self.button = {"name": "Allow", "identity": "question\x1fapprove\x1fresolve",
                           "pressable": True, "rect": [90, 0, 56, 32]}
            self.buttons = [self.button]
            self.reply_id = None
            self.ack = {"ok": {}}
            self.remaining = []
            self.window = wire_window(app, title=name)
            self.state_read = wire_state(self.window, workspace="here")

        def control(self, request, timeout=30):
            frame = walk.real_apps.frame
            message = request.get("message", {})
            if "CatalogueRequest" in message:
                query = message["CatalogueRequest"]
                assert query["query"]["app_id"] == self.app
                page = {"rows": self.offers, "revision": "1", "exhausted": True}
                return frame({"CatalogueResponse": {"correlation": query["correlation"],
                                                     "result": {"Ok": page}}})
            if "Invoke" in message:
                call = message["Invoke"]
                assert call["target"] == {"provider": "workspace:here",
                                          "address": self.offer["action"]["address"]}
                self.opened.append(self.app)
                return frame({"Receipt": {"invocation": self.reply_id or call["invocation"],
                                          "status": self.status}})
            if "ResourceRead" in message:
                if self.opened and self.after:
                    self.rows = self.after.pop(0)
                reading = super().control(request, timeout)
                reading["message"]["ResourceReading"]["correlation"] = message["ResourceRead"]["correlation"]
                return reading
            if request.get("op") == "list_targets":
                return {"targets": self.buttons}
            if request.get("op") == "click_named":
                self.presses.append(request)
                self.rows, self.buttons = self.remaining, []
                return self.ack
            if request.get("op") == "state_dump":
                return {"state": self.state_read}
            if request.get("op") == "windows":
                app = request["app_id"]
                self.window_reads.append(app)
                windows = [self.window] if app == self.app else []
                return {"answer": {"windows": windows}}
            return super().control(request, timeout)

    def setUp(self):
        self.enterContext(mock.patch.object(walk, "session_person", return_value="local"))
        self.enterContext(mock.patch.object(walk, "machine_sample", return_value={}))
        self.clock = self.enterContext(mock.patch.object(walk.time, "time", return_value=6))
        self.enterContext(mock.patch.dict(walk.never_came))
        self.enterContext(mock.patch.dict(walk.real_apps.LISTED))

    def launch(self, session):
        # The real walk clock starts at 4. The question arrives at 5 and is read at 6.
        driver = walk.Walk({"tl": {"id": session.app}}, "tl", Path("/nonexistent"),
                           Path("/nonexistent"), session=session)
        self.clock.side_effect = iter([4] + [6] * 50)
        return driver.op_launch({"answer": "Allow", "deadline": 0.3})

    def test_a_late_program_question_uses_its_own_approval_control(self):
        session = self.Session("so.tilo.feeds", "Feeds")
        session.after.insert(0, [])
        session.question["asked"]["record"]["device"] = "this-device"
        session.state_read["peers"] = {"own": {"publisher": "this-device", "user": "local"}}
        session.status = {"Completed": {"output": {"value": {"peer_id": 12}}}}
        self.assertEqual(self.launch(session)["opened"], session.app)
        self.assertEqual(session.opened, [session.app])
        self.assertEqual(session.presses, [{"op": "click_named", "verb": "activate",
                                            "identity": "question\x1fapprove\x1fresolve"}])

    def test_search_still_opens_once_and_needs_the_same_program_question(self):
        session = self.Session()
        driver = walk.Walk({"tl": {"id": session.app}}, "tl", Path("/nonexistent"),
                           Path("/nonexistent"), session=session)
        control = session.control
        self.clock.side_effect = iter([4] + [6] * 50)

        def search(request):
            if request.get("op") == "search_rows":
                return {"answer": {"query": "browser", "rows": [{"title": "Browser"}]}}
            if request.get("op") in ("key_down", "key_up", "type", "key"):
                if request.get("key") == "Enter":
                    session.opened.append("Enter")
                return {"ok": {}}
            return control(request)

        session.control = search
        driver.launch(deadline=0.3, answer="Allow", search="Browser")
        self.assertEqual(session.opened, ["Enter"])
        self.assertEqual(len(session.presses), 1)

    def test_only_a_matching_read_can_establish_the_request(self):
        for response in ("CatalogueResponse", "ResourceReading"):
            with self.subTest(response=response):
                session = self.Session()
                control = session.control

                def mismatched(request):
                    reply = control(request)
                    if response in reply.get("message", {}):
                        reply["message"][response]["correlation"] += 1
                    return reply

                session.control = mismatched
                with self.assertRaisesRegex(walk.Failed, "mismatched"):
                    self.launch(session)
                self.assertEqual(session.presses, [])

    def test_the_sheet_must_leave_and_the_window_must_belong_to_this_workspace(self):
        session = self.Session()
        with mock.patch.object(session, "targets", return_value=[session.button]), mock.patch.object(
                walk, "patience", return_value=0.05):
            with self.assertRaisesRegex(walk.Failed, "still on screen"):
                self.launch(session)
        self.assertEqual(len(session.presses), 1)
        session = self.Session()
        session.window["tab"] += 1
        with self.assertRaisesRegex(walk.Failed, "workspace owner"):
            self.launch(session)
        self.assertEqual(len(session.presses), 1)

    def test_no_input_without_one_matching_completed_open(self):
        for status in ("Accepted", {"Cancelled": {"message": "stopped"}},
                       {"Rejected": {"error": "NotPermitted"}},
                       {"Failed": {"error": {"code": "launch_failed"}}},
                       {"Completed": {"output": {"value": {"other": 1}}}},
                       {"Completed": {"output": {}}, "Accepted": {}}):
            with self.subTest(status=status):
                session = self.Session()
                session.status = status
                with self.assertRaises(walk.Failed):
                    self.launch(session)
                self.assertEqual(session.presses, [])
                self.assertEqual(session.opened, [session.app])
        session = self.Session()
        session.reply_id = "another"
        with self.assertRaisesRegex(walk.Failed, "different"):
            self.launch(session)
        self.assertEqual(session.presses, [])

    def test_wrong_offer_or_stale_question_prevents_the_open(self):
        for case in ("duplicate", "workspace", "app", "offline", "waiting"):
            with self.subTest(case=case):
                session = self.Session()
                if case == "duplicate":
                    session.offers.append(session.offer)
                if case == "workspace":
                    session.offer["provider"] = "workspace:elsewhere"
                if case == "app":
                    session.offer["app_id"] = "so.tilo.notes"
                if case == "offline":
                    session.offer["action"]["contract"]["availability"] = {"state": "unavailable"}
                if case == "waiting":
                    session.rows = [session.question]
                with self.assertRaises(walk.Failed):
                    self.launch(session)
                self.assertEqual((session.opened, session.presses), ([], []))

    def test_a_window_or_allow_alone_cannot_authorize_a_press(self):
        for path, value in [
                ("question.person", "another"), ("question.asked.by.program.app_id", "so.tilo.calendar"),
                ("question.asked.workspace", "another"), ("question.asked.record.device", "another"),
                ("question.asked.words", "Browser wants to use the camera"),
                ("question.action", "app.camera:here:so.tilo.browser#answer"),
                ("question.asked.askedAtMs", 2000), ("question.asked.offers", ["decline"]),
                ("button.identity", None), ("button.pressable", False), ("button.name", "Allow always"),
                ("button.identity", "question\x1fdecline\x1fresolve"),
                ("button.identity", "other\x1fapprove\x1fresolve")]:
            with self.subTest(path=path, value=value):
                session = self.Session()
                field, *keys, leaf = path.split(".")
                target = getattr(session, field)
                for key in keys:
                    target = target[key]
                target[leaf] = value
                with self.assertRaises(walk.Failed):
                    self.launch(session)
                self.assertEqual(session.presses, [])

    def test_a_question_must_appear_and_remain_unique_and_unchanged(self):
        for case in ("absent", "gone", "read denied", "duplicate", "changed", "two buttons"):
            with self.subTest(case=case):
                session = self.Session()
                other = copy.deepcopy(session.question)
                if case == "absent":
                    session.after = [[]]
                elif case == "gone":
                    session.after.append([])
                elif case == "read denied":
                    session.after.append("denied")
                elif case == "duplicate":
                    other["id"] = other["asked"]["record"]["record"] = "second"
                    session.after[0].append(other)
                elif case == "changed":
                    other["asked"]["facts"] = [{"label": "Site", "value": "changed.example"}]
                    session.after.append([other])
                else:
                    session.buttons.append(session.button)
                with self.assertRaises(walk.Failed):
                    self.launch(session)
                self.assertEqual(session.presses, [])

    def test_only_a_fresh_question_can_recover_after_a_lost_reply(self):
        session = self.Session()
        driver = walk.Walk({"tl": {"id": session.app}}, "tl", Path("/nonexistent"),
                           Path("/nonexistent"), session=session)
        session.ack = {}
        for case in ("lost", "replayed", "fresh"):
            self.clock.side_effect = iter([4] + [6] * 50)
            if case != "lost":
                session.rows = []
                session.opened.clear()
                session.after = [[session.question]]
                session.buttons = [session.button]
                session.ack = {"ok": {}}
            if case == "fresh":
                session.question["id"] = session.question["asked"]["record"]["record"] = "fresh"
                session.button["identity"] = "fresh\x1fapprove\x1fresolve"
                driver.launch(deadline=0.3, answer="Allow")
            else:
                with self.assertRaises(walk.Failed):
                    driver.launch(deadline=0.3, answer="Allow")
            self.assertEqual(session.opened, [session.app])
        self.assertEqual([p["identity"] for p in session.presses],
                         ["question\x1fapprove\x1fresolve", "fresh\x1fapprove\x1fresolve"])

    def test_an_unacknowledged_or_failed_answer_is_not_pressed_twice(self):
        for case in ("lost", "failed", "cancelled", "waiting"):
            with self.subTest(case=case):
                session = self.Session()
                if case == "lost":
                    session.ack = {}
                else:
                    session.remaining = [{"id": "question", "status": case}]
                with self.assertRaises(walk.Failed):
                    self.launch(session)
                self.assertEqual(len(session.presses), 1)

    def test_the_window_waited_for_is_the_one_the_open_named(self):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-open-"))
        session = self.Session()
        # The version names no app: the capabilities walk opens every app in turn.
        walked = walk.Walk({"tl": {"session_args": []}, "steps": []}, "tl", out, out / "state",
                           session=session)
        self.clock.side_effect = iter([4] + [6] * 50)
        found = walked.op_open(
            {"app": "so.tilo.browser", "answer": "Allow", "deadline": 0.3})
        self.assertEqual(found["opened"], "so.tilo.browser")
        self.assertEqual(session.opened, ["so.tilo.browser"], "the ask starts one launch")
        self.assertEqual(session.window_reads[-1], "so.tilo.browser",
                         "the window waited for is the app the op named")


class AnOpenOfAShownAppRaisesIt(unittest.TestCase):
    """A walk's `open` of an app the shell already shows asks the app to open again: what a
    person's press raises, and the window the step presses in afterwards."""

    class Session:
        opened_took = {}

        def __init__(self):
            self.raised = []

        def launch(self, ident, deadline=120.0):
            # The app already shows its window: the launcher answers with it, no ask made.
            return {"app_id": ident, "shown_ms": 3, "title": "Chat"}

        def open(self, ident, deadline=120.0):
            self.raised.append(ident)
            return {}

        def answering(self, app, deadline):
            return {}

    def test_a_shown_app_is_raised_by_the_open(self):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-open-"))
        session = self.Session()
        walked = walk.Walk({"tl": {"session_args": []}, "steps": []}, "tl", out, out / "state",
                           session=session)
        found = walked.op_open({"app": "so.tilo.chat", "deadline": 0.3})
        self.assertEqual(found["opened"], "so.tilo.chat")
        self.assertEqual(session.raised, ["so.tilo.chat"],
                         "the shown app is asked to open again, raising its window")


class AControlBehindANarrowWindowsSidebar(unittest.TestCase):
    """A window narrow enough to show one column at a time keeps its places behind its own Show
    sidebar: a step's wait and press open it first, as a person does, and find the control after."""

    class Session:
        """The window, its Show sidebar, and the places the button keeps until it is pressed."""

        def __init__(self):
            self.opened = False
            self.clicks = []
            self.pressed = []

        def windows(self, app=None):
            return [{"app_id": app, "frames": 1, "tab": 7,
                     "rect": [0.0, 0.0, 600.0, 700.0]}]

        def targets(self, names=(), identities=(), prefixes=(), doing=()):
            found = [{"name": "Show sidebar",
                      "identity": "tl:so.tilo.chat:root-1\u001fshow_sidebar",
                      "rect": [8.0, 8.0, 32.0, 32.0], "level": None}]
            if self.opened:
                found.append({"name": "Sub-agents",
                              "identity": "tl:so.tilo.chat:root-1\u001fsub_agents",
                              "rect": [10.0, 60.0, 120.0, 24.0], "level": None})
            return found

        def click_at(self, x, y):
            self.opened = True
            self.clicks.append((x, y))

        def click_named(self, name, verb="activate"):
            self.pressed.append(name)

    def walk_with(self, session):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-sidebar-"))
        walked = walk.Walk({"tl": {"id": "so.tilo.chat"}, "steps": []}, "tl", out, out / "state",
                           session=session)
        walked.PRESS_ANY_WITHIN = 0.05
        walked.SHOWN_BEHIND_SIDEBAR_WITHIN = 0.05
        return walked

    def test_a_press_opens_the_sidebar_it_was_behind(self):
        session = self.Session()
        found = self.walk_with(session).op_press_any(["Sub-agents"])
        self.assertEqual(found["pressed"], "Sub-agents")
        self.assertEqual(session.clicks, [(24.0, 24.0), (70.0, 72.0)],
                         "the window's Show sidebar is pressed where it stands, then the "
                         "place behind it where it draws: presses are a pointer's")

    def test_waiting_for_a_job_result_leaves_the_sidebar_alone(self):
        session = self.Session()
        with self.assertRaisesRegex(walk.Failed, "timed out"):
            self.walk_with(session).op_wait_for({"shown": "Import complete", "within": 0.05})
        self.assertEqual(session.clicks, [])

    def test_a_wait_for_a_control_behind_the_sidebar_opens_it_then_finds_it(self):
        session = self.Session()
        found = self.walk_with(session).op_wait_for({"shown": "Sub-agents"})
        self.assertEqual(found["shown"], "Sub-agents")
        self.assertEqual(session.clicks, [(24.0, 24.0)])


class AWindowAWalkNamesNoAppIn(unittest.TestCase):
    """The capabilities walk opens every app and names none as its own: the window a step's wait
    looks behind the sidebar is the one its `open` answered, waited for until the shell lays it
    out, and the places behind it are found after."""

    class Session:
        """Chat's window, answered before it stands, its Show sidebar, and the places behind it."""

        def __init__(self):
            self.opened = False
            self.clicks = []
            self.pressed = []
            self.window_answers = 0
            self.raised = []

        def launch(self, ident, deadline=120.0):
            # The shell answers the window's row before it has laid the window out.
            return {"app_id": ident, "shown_ms": 3, "title": "Chat", "tab": 7,
                    "kind": "Foreign", "rect": None}

        def open(self, ident, deadline=120.0):
            self.raised.append(ident)
            return {}

        def answering(self, app, deadline):
            return {}

        def windows(self, app=None):
            self.window_answers += 1
            # The first answers stand nowhere; then the window is where it stands.
            rect = None if self.window_answers <= 2 else [0.0, 0.0, 600.0, 700.0]
            return [{"app_id": app, "frames": 1, "tab": 7, "rect": rect}]

        def targets(self, names=(), identities=(), prefixes=(), doing=()):
            found = [{"name": "Show sidebar",
                      "identity": "tl:so.tilo.chat:root-1\u001fshow_sidebar",
                      "rect": [8.0, 8.0, 32.0, 32.0], "level": None}]
            if self.opened:
                found.append({"name": "Sub-agents",
                              "identity": "tl:so.tilo.chat:root-1\u001fsub_agents",
                              "rect": [10.0, 60.0, 120.0, 24.0], "level": None})
            return found

        def click_at(self, x, y):
            self.opened = True
            self.clicks.append((x, y))

        def click_named(self, name, verb="activate"):
            self.pressed.append(name)

    def walk_with(self, session):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-capabilities-"))
        walked = walk.Walk({"tl": {"session_args": []}, "steps": []}, "tl", out, out / "state",
                           session=session)
        walked.PRESS_ANY_WITHIN = 0.05
        walked.SHOWN_BEHIND_SIDEBAR_WITHIN = 0.05
        walked.WINDOW_LAID_WITHIN = 0.5
        return walked

    def test_the_window_the_open_answered_is_where_its_sidebar_is_opened(self):
        session = self.Session()
        walked = self.walk_with(session)
        found = walked.op_open({"app": "so.tilo.chat", "deadline": 0.3})
        self.assertEqual(found["opened"], "so.tilo.chat")
        self.assertEqual(session.raised, ["so.tilo.chat"],
                         "the shown app is asked to open again, raising its window")
        target = walked.op_wait_for({"shown": "Sub-agents"})
        self.assertEqual(target["shown"], "Sub-agents")
        self.assertEqual(session.clicks, [(24.0, 24.0)],
                         "Chat's window, waited for until it stood, holds the button pressed")


class HoldingEachOpenToTheBar(unittest.TestCase):
    """Every open in a walk that starts its app, read from the session's launch timings and held
    to the open bar: the session's log is all a walk's verdict reads, so the log here is one a
    session writes."""

    APP = "so.tilo.lang.gallery"

    class Session:
        def __init__(self, log):
            self.text = log

        def log(self):
            return self.text

    @staticmethod
    def line(at: str, message: str) -> str:
        """A line the session logs `at` seconds from now: after the walk asked, as the session's
        lines of an open always are."""
        from datetime import datetime, timezone
        when = datetime.fromtimestamp(time.time() + int(at), timezone.utc)
        return f"{when.strftime('%Y-%m-%dT%H:%M:%S.%f')}Z  INFO tilo::launch_latency: {message}"

    def opened(self, launch: int, at: str, spawn_us: int, present_us: int | None,
               app: str = APP, generation: int = 41) -> list[str]:
        named = f"launch_id={launch} launch_generation={generation} package_id={app}"
        lines = [self.line(at, f"application launch requested {named}"),
                 self.line(at, f"application launcher spawned {named} pid=7 "
                               f"request_to_spawn_us={spawn_us}"),
                 self.line(at, f"application toplevel mapped {named} spawn_to_map_us=31000")]
        if present_us is not None:
            lines.append(self.line(at, f"application first frame presented {named} "
                                       f"request_to_first_present_us={present_us}"))
        return lines

    def walk_with(self, lines: list[str]):
        spec = {"tl": {"id": self.APP, "package": "gallery"}, "steps": []}
        walked = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"),
                           session=self.Session("\n".join(lines)))
        # The walk began before every line here.
        walked.began_epoch = 0
        return walked

    @staticmethod
    def timed(opens: list[dict]) -> list[tuple]:
        return [(o["open"], o.get("ms"), o["spawn_ms"], o.get("map_ms")) for o in opens]

    def held(self, *walked) -> tuple[int, str, list]:
        """The `app-walk/open` check over walks that recorded these opens, as their checks keep
        them: its verdict, its page and its rows."""
        import tempfile
        root = Path(tempfile.mkdtemp(prefix="app-walk-opens-"))
        for index, opens in enumerate(walked):
            where = root / f"walk-{index}"
            where.mkdir()
            (where / "walk.json").write_text(json.dumps(
                {"walk": "gallery", "variants": {"tl": {"app": self.APP, "opens": opens}}}))
        verdict = walk.hold_opens(root, root / "open")
        return (verdict, (root / "open" / "opens.md").read_text(),
                json.loads((root / "open" / "opens.json").read_text()))

    def test_an_open_by_a_key_is_held_from_that_key_to_the_first_frame(self):
        # Enter on a search result opens the app: that key is the press a person waited from.
        named = f"launch_id=3 launch_generation=41 package_id={self.APP}"
        walked = self.walk_with([
            self.line("1", f"application launch requested {named}"),
            self.line("1", f"application launcher spawned {named} pid=7 "
                           f"request_to_spawn_us=12000"),
            self.line("1", f"application toplevel mapped {named} spawn_to_map_us=31000"),
            self.line("1", f"application first frame presented {named} "
                           f"request_to_first_present_us=90000 map_to_first_present_us=47000")])
        pressed = time.time()
        record = {"ops": [{"key": "Enter", "epoch": pressed},
                          {"window_of": self.APP, "epoch": pressed + 0.1}]}
        walked.hold_open(record, 60_000)
        self.assertGreater(record["open_ms"], 0)
        self.assertIn("map 31", record["open_where"])

    def test_a_step_that_only_finds_a_window_waits_for_no_first_frame(self):
        walked = self.walk_with([])
        record = {"ops": [{"window_of": self.APP, "epoch": time.time()}]}
        walked.hold_open(record, None)
        self.assertNotIn("open_ms", record)

    def test_the_first_open_is_cold_and_each_later_one_follows_a_quit(self):
        walked = self.walk_with(self.opened(1, "01", 9000, 80000)
                                + self.opened(2, "05", 8000, 95000)
                                + self.opened(3, "09", 7000, 60000, app="so.tilo.notes"))
        self.assertEqual(self.timed(walked.opens()),
                         [("cold", 80, 9, 31), ("after a quit", 95, 8, 31)])
        verdict, _page, rows = self.held(walked.opens())
        self.assertEqual((verdict, len(rows)), (0, 2))

    def test_a_restarted_session_s_launches_are_not_taken_for_earlier_ones(self):
        walked = self.walk_with(self.opened(1, "01", 9000, 80000)
                                + self.opened(1, "05", 8000, 95000, generation=42))
        self.assertEqual([(o["open"], o["ms"]) for o in walked.opens()],
                         [("cold", 80), ("after a quit", 95)])

    def test_each_open_says_how_busy_the_machine_was(self):
        walked = self.walk_with(self.opened(1, "01", 9000, 80000))
        walked.asking()
        opened, = walked.opens()
        self.assertGreaterEqual(opened["cpus"], 1)
        self.assertGreaterEqual(opened["load"], 0)
        self.assertIn(f"load {opened['load']} on {opened['cpus']} cores", walk.open_words(opened))

    def test_an_open_over_the_bar_is_red_with_its_numbers(self):
        walked = self.walk_with(self.opened(1, "01", 9000, 80000)
                                + self.opened(2, "05", 41000, 412000))
        verdict, page, _rows = self.held(walked.opens())
        self.assertEqual(verdict, 1)
        self.assertIn("| after a quit | 412 ms | 412 ms over the bar (launcher started after 41 ms",
                      page)
        self.assertIn(f"against the {walk.OPEN_BAR_MS} ms bar", page)

    def test_an_open_never_shown_is_red(self):
        walked = self.walk_with(self.opened(1, "01", 9000, None))
        verdict, page, _rows = self.held(walked.opens())
        self.assertEqual(verdict, 1)
        self.assertIn("| cold | never shown | never shown (launcher started after 9 ms", page)

    def test_an_open_asked_for_and_not_in_the_timings_is_red_not_a_pass(self):
        walked = self.walk_with([])
        self.assertEqual(walked.opens(), [])
        walked.asked_open = True
        verdict, page, _rows = self.held(walked.opens())
        self.assertEqual(verdict, 1)
        self.assertIn("record no open of it", page)

    def test_walks_that_recorded_no_open_are_red_not_a_pass(self):
        self.assertEqual(self.held([])[0], 1)

    def test_each_walk_s_opens_are_rows_of_the_one_check(self):
        cold = self.walk_with(self.opened(1, "01", 9000, 70000)).opens()
        verdict, _page, rows = self.held(cold, cold)
        self.assertEqual((verdict, len(rows)), (0, 2))

    def test_the_walk_s_page_lists_each_open_against_the_bar(self):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-test-"))
        walked = self.walk_with(self.opened(1, "01", 9000, 412000))
        report = {"walk": "gallery", "steps": [],
                  "variants": {"tl": {"app": self.APP, "session_start_ms": 900, "steps": [],
                                      "opens": walked.opens()}}}
        page = walk.write_report(report, out).read_text()
        self.assertIn("**tl** cold: 412 ms over the bar", page)

class FailingFastAfterAFailedStep(unittest.TestCase):
    """A walk run on a broken app: after one step fails, the steps that look for what it should
    have made fail at once, and the others wait less."""

    def walker(self):
        spec = {"tl": {"id": "chat", "package": "chat"}, "steps": []}
        walked = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"), session=None)
        walked.unmade = {}
        return walked

    def test_a_step_looking_for_what_a_failed_step_typed_is_not_reached(self):
        walked = self.walker()
        walked.unmade = {"Hello team": "send"}
        record = walked.step(5, {"id": "reply", "said": "Reply to the message",
                                 "ops": {"tl": [{"hover": {"prefix": "Hello"}}]}})
        self.assertEqual(record["not_reached_for"], "send")
        self.assertIn("'send' failed", record["failed"])
        self.assertEqual((record["took_ms"], walked.steps), (0, [record]))

    def test_what_a_step_not_reached_types_is_unmade_too(self):
        walked = self.walker()
        walked.unmade = {"Hello team": "send"}
        walked.step(5, {"id": "reply", "said": "Reply", "ops": [
            {"click": {"prefix": "Hello"}}, {"type": "Thanks all"}]})
        self.assertEqual(walked.unmade, {"Hello team": "send", "Thanks all": "reply"})

    def test_a_step_that_types_its_own_words_does_not_hang_on_another(self):
        ops = [{"type": "Hello"}, {"key": "Enter"}, {"must": ["Hello again"]}]
        self.assertIsNone(walk.hangs_on(walk.looked_for(ops), {"Hello team": "send"}))
        self.assertEqual(walk.typed_by(ops, "tl"), ["Hello"])

    def test_short_words_hang_on_nothing(self):
        self.assertIsNone(walk.hangs_on(["OK", "Hi"], {"Hi there, OK?": "send"}))

    def test_a_wait_a_failed_step_waited_out_does_not_wait_again(self):
        walk.never_came["calc to publish its actions"] = "open"
        try:
            began = time.monotonic()
            with self.assertRaisesRegex(walk.Failed, "step 'open' waited for calc"):
                walk.until_value("calc to publish its actions", lambda: None, 120)
            self.assertLess(time.monotonic() - began, 1)
            self.assertEqual(walk.until_value("something else", lambda: 7, 1), 7)
        finally:
            walk.never_came.clear()

    class Shell:
        """A shell showing the walk's own app, where a step opens a viewer and then fails."""

        def __init__(self):
            self.open = [{"app_id": "chat", "tab": 1}]
            self.closed = []

        def windows(self, app=None):
            return [w for w in self.open if app is None or w["app_id"] == app]

        def invoke(self, provider, resource, action, arguments=None):
            assert action == "close-tab", action
            self.closed.append(arguments["tab"])
            self.open = [w for w in self.open if str(w["tab"]) != arguments["tab"]]

        def key(self, _key):
            # The key opens a viewer, as Enter on a file does.
            self.open.append({"app_id": "so.tilo.viewer", "tab": 2})

        def snapshot(self, _path):
            raise walk.Failed("no display in this test")

        def targets(self):
            raise walk.Failed("no controls in this test")

    def test_a_failed_step_closes_the_windows_it_opened_and_keeps_the_app_s(self):
        spec = {"tl": {"id": "chat", "package": "chat"}, "steps": []}
        shell = self.Shell()
        walked = walk.Walk(spec, "tl", Path("/nonexistent"), Path("/nonexistent"), session=shell)
        walked.unmade = {}
        walked.op_key = lambda value: shell.key(value) or {"key": value}
        try:
            record = walked.step(3, {"id": "viewer", "said": "A file opens in its viewer", "ops": [
                {"key": "Enter"}, {"close_app": "so.tilo.missing"}]})
        finally:
            walk.patience_cut_by = None
        self.assertIn("no window of so.tilo.missing", record["failed"])
        self.assertEqual(record["closed_after_failure"], ["so.tilo.viewer"])
        self.assertEqual((shell.closed, shell.windows()), (["2"], [{"app_id": "chat", "tab": 1}]))

    def test_a_failure_cuts_the_patience_of_what_follows_until_the_walk_ends(self):
        self.assertEqual(walk.patience(20), 20)
        walk.patience_cut_by = "send"
        try:
            self.assertEqual(walk.patience(20), walk.CUT_PATIENCE)
            self.assertEqual(walk.patience(1), 1)
        finally:
            walk.patience_cut_by = None


class TheAppearanceAWindowShows(unittest.TestCase):
    """A window the app fills with a page whose ground is its own: the theme it wears is read
    from its chrome, never from the content's colour."""

    @staticmethod
    def shot(path, band, content):
        """A 200 x 200 shot: `content` over the window, `band` in the rows the app's header
        stands in under the shell's bar."""
        import struct
        import zlib
        width = height = 200
        rows = []
        for y in range(height):
            pixel = band if 48 <= y < 72 else content
            rows.append(b"\x00" + bytes(pixel) * width)
        def chunk(kind, body):
            return (struct.pack(">I", len(body)) + kind + body
                    + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF))
        data = (b"\x89PNG\r\n\x1a\n"
                + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(b"".join(rows)))
                + chunk(b"IEND", b""))
        path.write_bytes(data)
        return path

    def test_a_dark_theme_is_read_from_the_chrome_of_a_window_whose_page_is_light(self):
        import tempfile
        with tempfile.TemporaryDirectory() as where:
            path = self.shot(Path(where) / "page.png", (21, 27, 34), (255, 255, 255))
            shown = walk.window_pixels(path, [0, 0, 200, 200])
        self.assertFalse(shown["ground_dark"], "the page it shows is light")
        self.assertTrue(shown["chrome_dark"], "the header it draws is dark")
        self.assertTrue(walk.theme_shown(shown, True),
                        "the window drew the dark theme it says it did")

    def test_a_frame_from_the_appearance_before_is_refused(self):
        import tempfile
        with tempfile.TemporaryDirectory() as where:
            path = self.shot(Path(where) / "stale.png", (253, 253, 253), (255, 255, 255))
            shown = walk.window_pixels(path, [0, 0, 200, 200])
        self.assertFalse(walk.theme_shown(shown, True),
                         "a window still light in its chrome is the appearance before")


class ACountReadsTheAppsContent(unittest.TestCase):
    """The photo step means the picture's name is drawn twice, in Files and in Photos. The
    system's chrome is named after the same record — the window's tab in the strip, and the
    window's bar — so whether a count reads it depends on whether the title was set before the
    sample. A count reads the apps' content by default and leaves the chrome out; a step that
    means to count the chrome too says `"include": "chrome"`."""

    TAB = {"name": "walk.png",
           "identity": "tl:so.tilo.shell:root-abc\x1ftab:42\x1freorder_place",
           "rect": [651, 58, 104, 32]}
    BAR = {"name": "walk.png",
           "identity": "tl:so.tilo.shell:root-abc\x1fw25t-01a2\x1fbring_forward",
           "rect": [540, 90, 300, 40]}
    ROW = {"name": "walk.png",
           "identity": "tl:so.tilo.file-explorer:root-def\x1fopen_entry",
           "rect": [210, 220, 404, 36]}
    CAPTION = {"name": "walk.png", "rect": [884, 461, 356, 25]}

    def test_the_photo_step_counts_the_two_drawings_of_the_file(self):
        self.assertEqual(
            walk.counted_targets([self.TAB, self.BAR, self.ROW, self.CAPTION], "walk.png"),
            [self.ROW, self.CAPTION],
            "the app's row and caption, never the window's tab or bar")

    def test_counting_the_chrome_also_is_what_include_chrome_says(self):
        self.assertEqual(
            walk.counted_targets([self.TAB, self.BAR, self.ROW, self.CAPTION], "walk.png",
                                 "chrome"),
            [self.TAB, self.BAR, self.ROW, self.CAPTION],
            "the opt-in reads every drawing, the chrome's included")

    def test_a_count_refuses_an_include_it_does_not_know(self):
        with self.assertRaises(walk.Failed) as refused:
            walk.count_include({"see": "walk.png", "is": 2, "include": "window_bar"})
        self.assertIn("content", str(refused.exception))
        self.assertEqual(walk.count_include({"see": "walk.png", "is": 2}), "content",
                         "a count that says nothing reads the app's content")
        self.assertEqual(
            walk.count_include({"see": "walk.png", "is": 2, "include": "chrome"}), "chrome")

    def test_only_the_style_switchs_count_reads_the_chrome(self):
        counts = {}
        for name in ("capabilities-unused-styles.json", "files.json"):
            spec = json.loads((HERE / "app-walks" / name).read_text())
            for step in spec["steps"]:
                for op in step["ops"]:
                    if "count" in op:
                        counts.setdefault(step["id"], []).append(op["count"])
        self.assertEqual(counts["the-switch-offers-it"][0].get("include"), "chrome",
                         "the style switch is the shell's chrome, so its count says so")
        self.assertIsNone(counts["photo"][0].get("include"),
                          "the photo step counts the apps' content")
        self.assertIsNone(counts["video"][0].get("include"),
                          "the video step counts the apps' content")


if __name__ == "__main__":
    unittest.main()
