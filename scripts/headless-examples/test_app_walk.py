"""What the app walk reads and how it names a control: no session and no app is started.

The walk drives two versions of one app from one step file, so the file itself is
what can drift: an op the driver stopped having, a selector that names neither
version, a read-back that no longer finds the notes an app lists. Each is held
here, on the walk's own helpers and on every step file in `app-walks/`.
"""
import datetime
import importlib.util
import json
import re
import time
import unittest
from pathlib import Path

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

    def test_the_answer_a_walk_gives_is_the_first_question_a_yes_answers(self):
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
        from unittest.mock import Mock, patch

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
        for choice, target in (({"name": page.name}, page), ({"path": "$FILES/" + page.name}, page),
                               ({"name": "deck.pptx"}, self.folder / "deck.pptx")):
            self.driver.chooser_question = Mock(side_effect=[{"id": "request"}, None])
            self.driver.op({"choose": choice})
            self.assertEqual(self.commands.call_args.args[0],
                             self.owner + ["realpath", "--", str(target)])
            self.driver.session.invoke.assert_called_once_with(
                walk.INVOCATIONS_APP, "request", walk.ASKED_RESOLVE,
                {"resolution": "approve", "files": [target.as_uri()]})
            self.driver.session.invoke.reset_mock()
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
    """A window's frame count moves when the compositor takes its commit, a frame before the
    display composes it: a theme op waits for the window to draw the theme and then for the
    display to present it, or what follows looks at the frame from before the theme."""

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

    class Session:
        """What the op asks during an answered open: the launch, the question, and the windows."""

        opened_took = {"listing_ms": 1, "invoke_ms": 1}

        def __init__(self):
            self.opened = []
            self.window_reads = []

        def open(self, ident, deadline=120.0):
            self.opened.append(ident)

        def windows(self, app=None):
            self.window_reads.append(app)
            if app == "so.tilo.browser":
                return [{"app_id": app, "frames": 1}]
            return []

        def answering(self, app, deadline):
            return {}

    def test_the_window_waited_for_is_the_one_the_open_named(self):
        import tempfile
        out = Path(tempfile.mkdtemp(prefix="app-walk-open-"))
        session = self.Session()
        # The version names no app: the capabilities walk opens every app in turn.
        walked = walk.Walk({"tl": {"session_args": []}, "steps": []}, "tl", out, out / "state",
                           session=session)
        walked.op_wait_for = lambda value: {}
        walked.op_press_any = lambda value: {}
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
