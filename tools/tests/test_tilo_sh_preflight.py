"""The parts of tools/release/tilo_sh_preflight.py that read what the Lounge's server wrote and what
a deployment configured, without starting a pod."""

import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import types
import unittest

# The preflight reads the manifests with PyYAML, which these tests never call.
sys.modules.setdefault("yaml", types.ModuleType("yaml"))
SPEC = importlib.util.spec_from_file_location(
    "tilo_sh_preflight", Path(__file__).resolve().parents[1] / "release/tilo_sh_preflight.py"
)
PREFLIGHT = importlib.util.module_from_spec(SPEC)
sys.modules["tilo_sh_preflight"] = PREFLIGHT
SPEC.loader.exec_module(PREFLIGHT)

SERVER_TOML = """
web_listen = "0.0.0.0:4443"

[web_tls.files]
chain = "/run/tilo-rooms/tls/link.crt"
key = "/run/tilo-rooms/tls/link.key"
host = "link.example.org"

[[kept]]
id = "9cd7d390-16b9-425a-bcf5-d2077dbfa9b9"
"""


def web_host(endpoint: str, person: bytes) -> str:
    return json.dumps({
        "hostCert": {"user_public_key": list(person), "device_public_key": [1] * 32},
        "address": {"endpointAddr": {"id": endpoint, "addrs": []}, "relayUrl": None,
                    "web": {"origin": "https://link.example.org:4443", "certificate_sha256": None}},
        "origin": "https://link.example.org:4443",
    })


def relay(env: list[dict], mounts: list[dict], volumes: list[dict], configmaps: dict) -> "PREFLIGHT.Pod":
    deployment = {
        "metadata": {"name": "tilo-sh-relay"},
        "spec": {"template": {"spec": {
            "securityContext": {"runAsUser": 10001},
            "containers": [{"name": "room-service", "image": "registry.tilo.so/tilo/lounge@sha256:" + "0" * 64,
                            "ports": [{"name": "web", "containerPort": 4443}], "env": env,
                            "volumeMounts": mounts}],
            "volumes": volumes,
        }}},
    }
    work = Path(tempfile.mkdtemp())
    return PREFLIGHT.Pod(deployment, configmaps, PREFLIGHT.Secrets(work, work), work, "release")


class ServerConfigurationTests(unittest.TestCase):
    # The server's configuration comes from the ConfigMap the container mounts where
    # TILO_SERVER_CONFIG points, and says where and by which name its HTTPS answers.
    def test_the_listener_is_the_configured_web_ui_by_its_certificate_name(self):
        pod = relay(
            env=[{"name": "TILO_SERVER_CONFIG", "value": "/etc/tilo/server/server.toml"}],
            mounts=[{"name": "server", "mountPath": "/etc/tilo/server", "readOnly": True}],
            volumes=[{"name": "server", "configMap": {"name": "tilo-sh-relay-server"}}],
            configmaps={"tilo-sh-relay-server": {"data": {"server.toml": SERVER_TOML}}},
        )
        container = pod.spec["containers"][0]
        config = pod.server_config(container)
        self.assertEqual(config["kept"][0]["id"], "9cd7d390-16b9-425a-bcf5-d2077dbfa9b9")
        pod.trust["room-service"] = Path("/ca.pem")
        listener, path = pod.listener(container)
        self.assertEqual((listener.scheme, listener.port, listener.host, path),
                         ("https", 4443, "link.example.org", "/mode"))
        self.assertEqual(listener.curl("/mode"), [
            "--cacert", "/ca.pem", "--resolve", "link.example.org:4443:127.0.0.1",
            "https://link.example.org:4443/mode"])

    # A server on its person's local certificate is asked unverified, at the server's default
    # port when its configuration names none; one that serves no web UI is not asked.
    def test_a_local_certificate_and_no_web_ui(self):
        listener = PREFLIGHT.web_listener({}, None)
        self.assertEqual((listener.port, listener.host), (8443, "localhost"))
        self.assertIn("--insecure", listener.curl("/mode"))
        self.assertIsNone(PREFLIGHT.web_listener({"web_listen": ""}, None))

    # A container without a server configuration is asked as its readiness probe says.
    def test_a_probe_without_configuration(self):
        pod = relay(env=[], mounts=[], volumes=[], configmaps={})
        container = pod.spec["containers"][0]
        container["readinessProbe"] = {"httpGet": {"port": "web", "path": "/healthz"}}
        listener, path = pod.listener(container)
        self.assertEqual((listener.scheme, listener.port, path), ("http", 4443, "/healthz"))


class IdentityTests(unittest.TestCase):
    # The identity is what the daemon wrote under its state: web-host.json in its device's own
    # state, and the records of the workspaces it keeps.
    def test_identity_reads_the_daemons_own_files(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            service = state / "state/tilo/device/own/service"
            (service / "workspaces").mkdir(parents=True)
            (service / "web-host.json").write_text(web_host("ab" * 32, bytes(range(32))))
            (service / "workspaces/9cd7d390-16b9-425a-bcf5-d2077dbfa9b9.workspace").write_bytes(b"x")
            (service / "workspaces/9cd7d390-16b9-425a-bcf5-d2077dbfa9b9.wait-list").write_bytes(b"x")
            found = PREFLIGHT.identity(state)
            self.assertEqual(found, PREFLIGHT.Identity(
                "ab" * 32, bytes(range(32)).hex(), ("9cd7d390-16b9-425a-bcf5-d2077dbfa9b9",)))

    # A state the daemon never wrote names nobody.
    def test_an_empty_state_names_nobody(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertEqual(PREFLIGHT.identity(Path(directory)), PREFLIGHT.Identity(None, None, ()))
            self.assertEqual(PREFLIGHT.identity(Path(directory) / "missing"), PREFLIGHT.Identity(None, None, ()))

    # What the live server left is compared file by file.
    def test_the_digest_names_every_file_by_its_contents(self):
        with tempfile.TemporaryDirectory() as directory:
            tree = Path(directory)
            (tree / "a").mkdir()
            (tree / "a/b").write_text("one")
            before = PREFLIGHT.digest(tree)
            (tree / "a/b").write_text("two")
            self.assertEqual(list(before), ["a/b"])
            self.assertNotEqual(PREFLIGHT.digest(tree), before)


if __name__ == "__main__":
    unittest.main()
