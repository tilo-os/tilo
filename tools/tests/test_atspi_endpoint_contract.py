import importlib.util
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).resolve().parents[1] / "policy/check_atspi_endpoint_contract.py"
SPEC = importlib.util.spec_from_file_location("check_atspi_endpoint_contract", SCRIPT)
contract = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(contract)


class AtspiEndpointContractTests(unittest.TestCase):
    def test_shared_factory_retains_both_adapters_before_new_windows_are_shown(self):
        source = (SCRIPT.parents[2] / "crates/ui/ui-app/src/app/native_runner.rs").read_text()
        self.assertEqual(contract.adapter_registration_errors(source), [])
        registration = "create_accessibility_adapter(event_loop, &window, self.a11y_proxy.clone());"
        self.assertEqual(source.count(registration), 2)
        for occurrence in (0, 1):
            with self.subTest(view=occurrence):
                parts = source.split(registration)
                mutated = registration.join(parts[:occurrence + 1]) + "None;" + registration.join(parts[occurrence + 1:])
                self.assertTrue(contract.adapter_registration_errors(mutated))
        with self.subTest(phase="unconnected constructor is not a provider"):
            self.assertTrue(contract.adapter_registration_errors(source.replace(
                "Some(PrimaryA11yAdapter::with_event_loop_proxy(",
                "drop(PrimaryA11yAdapter::with_event_loop_proxy(",
            )))
        for name in ("resumed", "create_native_floating_window"):
            with self.subTest(phase="registration after visibility", view=name):
                body = contract.function_body(source, name)
                self.assertIsNotNone(body)
                delayed = body.replace(registration, "None;", 1)
                creation = delayed.find(".create_window(")
                show = delayed.find("window.set_visible(true);", creation)
                self.assertGreater(show, creation)
                delayed = delayed[:show] + delayed[show:].replace(
                    "window.set_visible(true);",
                    "window.set_visible(true);\n" + ("self.a11y_adapter = " if name == "resumed" else "let a11y_adapter = ") + registration,
                    1,
                )
                self.assertTrue(contract.adapter_registration_errors(source.replace(body, delayed)))

    def test_the_client_reaches_the_guest_through_the_harness_and_never_ships(self):
        repository = SCRIPT.parents[2]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in ("tools/atspi_external_client.py", "os/dev/vm.sh", "os/Containerfile"):
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text((repository / name).read_text(encoding="utf-8"), encoding="utf-8")
            self.assertEqual(contract.external_client_errors(root), [])
            containerfile = root / "os/Containerfile"
            original = containerfile.read_text(encoding="utf-8")
            containerfile.write_text(
                original + "COPY tools/atspi_external_client.py /usr/libexec/tilo/atspi-external-client.py\n",
                encoding="utf-8")
            self.assertEqual(contract.external_client_errors(root), [
                "os/Containerfile: the image ships the external AT-SPI client, which is test tooling"])
            containerfile.write_text(original, encoding="utf-8")
            harness = root / "os/dev/vm.sh"
            harness.write_text(harness.read_text(encoding="utf-8").replace(
                '"tools/atspi_external_client.py ', '"tools/other.py '), encoding="utf-8")
            self.assertEqual(contract.external_client_errors(root), [
                "os/dev/vm.sh: the VM harness does not deliver the external AT-SPI client into the guest"])

    def audit_update(self, update, *, source="crates/ui/ui-app/src/app.rs",
                     cargo='accesskit_winit = "0.34.0"', change=None):
        # Every graph this contract reads needs the tree's serde wire: the Linux
        # endpoint is the session, and the window sends its tree to it.
        if "accesskit = " not in cargo:
            cargo = cargo + '\naccesskit = { version = "0.25.0", features = ["serde"] }\n'
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            repository = SCRIPT.parents[2]
            files = {
                "crates/ui/ui-app/Cargo.toml": cargo,
                source: "\n".join([
                    "accesskit_winit::Adapter::with_event_loop_proxy",
                    "self.app.dispatch_a11y_action(req.target_node, &action)",
                    "self.a11y_adapter = None;",
                    update,
                ]),
                "crates/ui/ui-base/src/accesskit_bridge.rs": "\n".join([
                    "ak.set_live(match politeness",
                    "ak.set_live_atomic()",
                    "if !access.state.protected",
                ]),
                "crates/desktop/compositor/src/accessibility.rs": "\n".join([
                    "accesskit_unix::Adapter",
                    "self.rx.try_iter()",
                    "wake.ping()",
                    "self.adapter.update_if_active",
                ]),
            }
            # Keep the unrelated native lifecycle and acceptance contracts valid
            # while each test varies only the shared tree-update expression.
            files["crates/desktop/compositor/src/native.rs"] = "\n".join([
                "drop(native_accessibility);",
                "drop(display);",
            ])
            for name in (
                "apps/tl/files/tilo-app.toml",
                "apps/tl/photos/tilo-app.toml",
                "apps/tl/settings/tilo-app.toml",
                "crates/ui/ui-app/src/app/window_targets.rs",
                "crates/ui/ui-app/src/app/floating.rs",
                "crates/ui/ui-chrome/src/floating_surface/wire.rs",
                "crates/desktop/session/src/a11y.rs",
                "crates/desktop/session/src/app_tabs.rs",
                "tools/atspi_external_client.py",
                "os/dev/vm.sh",
                "os/Containerfile",
            ):
                files[name] = (repository / name).read_text(encoding="utf-8")
            if change:
                path, original, replacement = change
                self.assertEqual(files[path].count(original), 1)
                files[path] = files[path].replace(original, replacement)
            for name, source in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            return contract.audit(root)

    def test_a_window_edit_must_reach_the_same_connections_export(self):
        sender = "crates/ui/ui-app/src/app/window_targets.rs"
        pump = "crates/ui/ui-app/src/app/floating.rs"
        tabs = "crates/desktop/session/src/app_tabs.rs"
        session = "crates/desktop/session/src/a11y.rs"
        self.assertEqual(self.audit_update(self.NATIVE_UPDATE), [])
        for path, original, replacement in (
            (pump, "self.send_accessibility_tree(client, instance)?;",
             "// self.send_accessibility_tree(client, instance)?;"),
            (sender, "self.build_a11y_controls(self.accessibility.export_scale)",
             "unrelated() /* self.build_a11y_controls(self.accessibility.export_scale) */"),
            (sender, "changed.push((id, node.clone()));", "drop(node.clone());"),
            (sender, "nodes.append(&mut published);", "drop(published);"),
            (sender, "let said = Some((name.clone(), tree.focus));", "let said = None;"),
            (sender, "tree.nodes = nodes;", "tree.nodes.clear();"),
            (sender, "tree,\n                name,\n                instance,",
             "tree: unrelated(), name, instance,"),
            (tabs, "self.windows.set(tab, connection, window, tree)", "false"),
            (session, "window.connection == connection", "true"),
            (session, "changed(window.tree, tree)", "tree"),
            (session, "nodes.extend(update.nodes);", "/* nodes.extend(update.nodes); */"),
            (session, "nodes: reached,", "nodes: Vec::new(),"),
            (session, "exported.adapter.update_if_active(|| tree);",
             "exported.adapter.update_if_active(|| unrelated());"),
        ):
            with self.subTest(path=path, removed=original):
                errors = self.audit_update(self.NATIVE_UPDATE, change=(path, original, replacement))
                self.assertEqual(len(errors), 1, errors)
                self.assertTrue(errors[0].startswith(path + ":"), errors)

    def test_atspi_endpoint_contract_requires_a_default_connected_native_update_path(self):
        with self.subTest(phase='native update reaches adapter with both rustfmt shapes'):
            for argument in (
                "app_ref.build_a11y_tree_update(scale)",
                "\n    app_ref.build_a11y_tree_update(scale),\n",
            ):
                with self.subTest(argument=argument):
                    self.assertEqual(self.audit_update(
                        "adapter.update_if_active(|| {\n"
                        f"tilo_ui_base::accesskit_bridge::native_tree_update({argument})\n"
                        "});"
                    ), [])
        with self.subTest(phase='native host extraction preserves endpoint contract'):
            self.assertEqual(self.audit_update(
                "adapter.update_if_active(|| {\n"
                "tilo_ui_base::accesskit_bridge::native_tree_update(\n"
                "    app_ref.build_a11y_tree_update(scale),\n"
                ")\n"
                "});",
                source="crates/ui/ui-app/src/app/host.rs",
            ), [])
        with self.subTest(phase='default native runner feature preserves endpoint contract'):
            self.assertEqual(self.audit_update(
                self.NATIVE_UPDATE,
                source="crates/ui/ui-app/src/app/native_runner.rs",
                cargo="\n".join([
                    "[features]",
                    'default = ["native"]',
                    'native = ["dep:accesskit_winit"]',
                    "[dependencies]",
                    'accesskit_winit = { version = "0.34.0", optional = true }',
                ]),
            ), [])
        with self.subTest(phase='optional adapter outside default features is rejected'):
            self.assertIn(
                "crates/ui/ui-app/Cargo.toml: AccessKit winit adapter is not enabled by default",
                self.audit_update(
                    self.NATIVE_UPDATE,
                    cargo="\n".join([
                        "[features]",
                        "default = []",
                        'native = ["dep:accesskit_winit"]',
                        "[dependencies]",
                        'accesskit_winit = { version = "0.34.0", optional = true }',
                    ]),
                ),
            )
        with self.subTest(phase='a per-process Linux publisher is rejected'):
            self.assertTrue(any(
                "the toolkit enables accesskit_unix" in error
                for error in self.audit_update(
                    self.NATIVE_UPDATE,
                    cargo="\n".join([
                        "[features]",
                        'default = ["native"]',
                        'native = ["dep:accesskit_winit"]',
                        "[dependencies]",
                        'accesskit_winit = { version = "0.34.0", optional = true, features = ["accesskit_unix"] }',
                    ]),
                )
            ))
        with self.subTest(phase="a window of its own's tree carries the app's shared tree"):
            self.assertEqual(self.audit_update(
                "adapter.update_if_active(|| part_bar::window_tree_update(app_ref, bar, scale));\n"
                + self.WINDOW_TREE
            ), [])
        with self.subTest(phase="a window tree without the app's shared tree is rejected"):
            self.assertIn("crates/ui/ui-app/src/app.rs: missing shared AT-SPI tree updates", self.audit_update(
                "adapter.update_if_active(|| part_bar::window_tree_update(app_ref, bar, scale));\n"
                + self.WINDOW_TREE.replace("app.build_a11y_tree_update(scale)", "accesskit::TreeUpdate::default()")
            ))
        with self.subTest(phase="a window tree that skips the native conversion is rejected"):
            self.assertIn("crates/ui/ui-app/src/app.rs: missing shared AT-SPI tree updates", self.audit_update(
                "adapter.update_if_active(|| part_bar::window_tree_update(app_ref, bar, scale));\n"
                + self.WINDOW_TREE.replace("tilo_ui_base::accesskit_bridge::native_tree_update(update)", "update")
            ))
        with self.subTest(phase="a window tree that never reaches the adapter is rejected"):
            self.assertIn("crates/ui/ui-app/src/app.rs: missing shared AT-SPI tree updates", self.audit_update(
                "adapter.update_if_active(|| unrelated_tree);\n" + self.WINDOW_TREE
            ))
        with self.subTest(phase='disconnected tree build does not satisfy update contract'):
            self.assertIn("crates/ui/ui-app/src/app.rs: missing shared AT-SPI tree updates", self.audit_update(
                "tilo_ui_base::accesskit_bridge::native_tree_update(app_ref.build_a11y_tree_update(scale));\n"
                "adapter.update_if_active(|| unrelated_tree);"
            ))
        with self.subTest(phase='dropping built tree does not satisfy update contract'):
            self.assertIn("crates/ui/ui-app/src/app.rs: missing shared AT-SPI tree updates", self.audit_update(
                "adapter.update_if_active(|| {\n"
                "tilo_ui_base::accesskit_bridge::native_tree_update(app_ref.build_a11y_tree_update(scale));\n"
                "unrelated_tree\n});"
            ))

    WINDOW_TREE = (
        "pub(super) fn window_tree_update(\n"
        "    app: &mut App,\n"
        "    bar: &SlotBar,\n"
        "    scale: f64,\n"
        ") -> accesskit::TreeUpdate {\n"
        "    let mut update = app.build_a11y_tree_update(scale);\n"
        "    if let Some(row) = bar.accessibility(app) {\n"
        "        tilo_ui_base::accesskit_bridge::publish_host_part(&mut update, &row, scale);\n"
        "    }\n"
        "    tilo_ui_base::accesskit_bridge::native_tree_update(update)\n"
        "}\n"
    )

    NATIVE_UPDATE = (
        "adapter.update_if_active(|| {\n"
        "tilo_ui_base::accesskit_bridge::native_tree_update(app_ref.build_a11y_tree_update(scale))\n"
        "});"
    )


if __name__ == "__main__":
    unittest.main()
