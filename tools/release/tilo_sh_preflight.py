#!/usr/bin/env python3
"""tilo.sh's pods, started on this machine from tilo/infra's manifests before a release pins them.

A release changes two things at once: the images tilo/infra pins and, often, the environment its
manifests give them. Either can stop a pod, and Argo only finds out once production runs it. This
starts the pods here instead, with rootless podman and no network, so nothing reaches tilo.sh or
anything else:

  1. what production runs now: the pods of tilo/infra's committed tree (BASE, default HEAD) on a
     scratch volume, until each answers as its readiness says;
  2. the release: the pods of the working tree (the new pins and whatever else it changes) on the
     same volume, as Argo's rollout replaces the first, and then once more, as a later restart
     starts them. Each must answer every time.

The Lounge is who its server says it is in the web-host.json it writes (its device's endpoint id,
which the web entry, the API server and the VM hosts dial, and its person's key), with the
workspaces whose records it keeps. A release that serves from the state directory the live pods
used must keep all of that across the upgrade. A release that starts its server afresh in a
directory of its own must leave every file of the earlier one as it was, and be the same server
after its restart as before it.

With --state DIR the volume starts as a copy of DIR (the live relay's state, read-only) instead of
empty, and step 1 is skipped when --no-base says so. Step 1 needs nothing of the release, so a
release starts it while its images are still being built (--live-only), and the run that has the
pins goes on from the volume it left (--live-ran).

Before starting the release's pods it checks every TILO_* variable a manifest sets against the
image it is set for: a name no file in the image mentions is one the build no longer reads (a
renamed or dropped setting), which a pod would otherwise ignore or refuse.

Only the pods' own images run (registry.tilo.so/tilo/...); a sidecar of another image (Caddy, a
Python helper) is left out and named. A container that serves (one with ports) is started with its
image's entrypoint and the manifest's args: its command in the manifest is production's own wait
for the certificate and the public names, which a machine with no network never sees. Init
containers and the other containers of our images run as the manifest says.

A container whose server configuration (TILO_SERVER_CONFIG) a ConfigMap holds is asked for /mode
over HTTPS at its web_listen, by the name its web_tls files are for. The certificate those files
name comes from Let's Encrypt in production; here one is made for that name, and the answer must
verify against it.

usage: tilo_sh_preflight.py --infra DIR --work DIR [--base REV] [--state DIR] [--no-base | --live-only | --live-ran]
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import time
import tomllib

import yaml

APPS = ("apps/tilo-sh-relay", "apps/tilo-api", "apps/tilo-web")
# The ConfigMap the relay mounts from the VM hosts' app (plans.json).
SHARED = ("apps/tilo-sh-vm-host",)
# Each Secret the pods name, by the sops file that holds it: its keys are in clear there.
SECRET_FILES = {
    "tilo-sh-relay-secrets": "clusters/prod/apps/tilo-sh-vm-host/tilo-sh-relay-secrets.sops.yaml",
}
OURS = "registry.tilo.so/tilo/"
# How a serving container with neither a readiness probe nor a server configuration is known to
# serve: the Lounge of a build from before its server read one answered /mode on plain HTTP.
READY_WITHOUT_PROBE = {"room-service": ("http", "/mode")}
READY_SECS = 180
# Where the Lounge image keeps its state when the deployment names no directory.
DEFAULT_STATE = "/run/tilo-workspaces"
# The server's web listener when its configuration names none.
DEFAULT_WEB_LISTEN = "0.0.0.0:8443"


@dataclass(frozen=True)
class Listener:
    """Where a container answers HTTP: PORT, over TLS when SCHEME is https, by the name HOST,
    verified against the certificate CACERT (a file on this machine), or unverified without one."""

    scheme: str
    port: int
    host: str = "127.0.0.1"
    cacert: Path | None = None

    def curl(self, path: str) -> list[str]:
        """curl's arguments for PATH here, from inside the pod's network."""
        url = f"{self.scheme}://{self.host}:{self.port}{path}"
        if self.scheme != "https":
            return [url]
        tls = ["--cacert", str(self.cacert)] if self.cacert else ["--insecure"]
        return [*tls, "--resolve", f"{self.host}:{self.port}:127.0.0.1", url]


def web_tls_files(config: dict) -> dict | None:
    """The certificate files a server configuration serves its web UI with: `[web_tls.files]`'s
    chain, key and host. None for the certificate its person's local CA issues."""
    tls = config.get("web_tls")
    return tls.get("files") if isinstance(tls, dict) else None


def web_listener(config: dict, cacert: Path | None) -> Listener | None:
    """Where the server a configuration describes answers its web UI: web_listen, by the name its
    certificate files are for, verified against CACERT. A server on its person's local certificate
    is asked unverified, by the name that certificate gives this machine; one that serves no web UI
    in its own process (`web_listen` empty) is not asked at all."""
    listen = config.get("web_listen", DEFAULT_WEB_LISTEN)
    if not listen:
        return None
    port = int(str(listen).rsplit(":", 1)[1])
    files = web_tls_files(config)
    if files:
        return Listener("https", port, files.get("host") or "localhost", cacert)
    return Listener("https", port, "localhost", None)


def say(message: str) -> None:
    print(f"preflight: {message}", file=sys.stderr, flush=True)


def die(message: str) -> None:
    say(message)
    sys.exit(1)


def run(*args: str, check: bool = True, **kwargs) -> subprocess.CompletedProcess:
    kwargs.setdefault("text", True)
    return subprocess.run(args, check=check, **kwargs)


# A pod's cgroup under systemd's user manager fails to start on hosts whose user slice already
# holds one by that unit name; plain cgroupfs works wherever rootless podman does.
PODMAN = ("podman", "--cgroup-manager=cgroupfs")


def podman(*args: str, check: bool = True, capture: bool = True) -> str:
    result = run(*PODMAN, *args, check=False, capture_output=capture)
    if check and result.returncode != 0:
        die(f"podman {' '.join(args[:3])}… failed: {(result.stderr or '').strip()}")
    return (result.stdout or "").strip()


def render(tree: Path) -> dict[str, list[dict]]:
    """Every Deployment and ConfigMap the apps make, by kind."""
    docs: dict[str, list[dict]] = {"Deployment": [], "ConfigMap": []}
    for app in APPS + SHARED:
        out = run("kubectl", "kustomize", str(tree / app), capture_output=True).stdout
        for doc in yaml.safe_load_all(out):
            if doc and doc.get("kind") in docs:
                docs[doc["kind"]].append(doc)
    return docs


def tree_at(infra: Path, rev: str, into: Path) -> Path:
    """tilo/infra's files at REV, unpacked under INTO."""
    shutil.rmtree(into, ignore_errors=True)
    into.mkdir(parents=True)
    archive = run("git", "-C", str(infra), "archive", rev, *APPS, *SHARED, *SECRET_FILES.values(),
                  capture_output=True, text=False).stdout
    run("tar", "-x", "-C", str(into), input=archive, text=False)
    return into


class Secrets:
    """Stand-ins for the Secrets the pods mount: one file per key the sops file lists. A root is
    64 hex characters, and the same one for both steps, as the operator's is."""

    def __init__(self, infra: Path, work: Path):
        self.dir = work / "secrets"
        self.infra = infra

    def path(self, name: str) -> Path:
        source = SECRET_FILES.get(name)
        if source is None:
            die(f"a pod mounts the Secret {name}, which this script knows no sops file of")
        out = self.dir / name
        if out.exists():
            return out
        doc = yaml.safe_load((self.infra / source).read_text())
        keys = list((doc.get("stringData") or {}) | (doc.get("data") or {}))
        out.mkdir(parents=True)
        for key in keys:
            value = secrets.token_hex(32) if key.startswith("room-root") else "preflight"
            (out / key).write_text(value)
        return out

    def value(self, name: str, key: str) -> str:
        return (self.path(name) / key).read_text()


def image_names(image: str) -> set[str]:
    """Every run of TILO_* names any file of IMAGE holds. A program's string literals sit back to
    back, so one run can hold several names: a name is read when it is part of one."""
    podman("pull", "-q", image)
    script = ('mnt=$(podman image mount "$1") && trap \'podman image unmount "$1" >/dev/null\' EXIT && '
              'grep -rhoasE "TILO_[A-Z0-9_]+" "$mnt/usr" "$mnt/srv" "$mnt/etc" 2>/dev/null | sort -u')
    out = run("podman", "unshare", "sh", "-c", script, "sh", image, capture_output=True, check=False).stdout
    return set(out.split())


def unread_settings(docs: dict[str, list[dict]]) -> list[str]:
    problems = []
    names_of: dict[str, set[str]] = {}
    for deployment in docs["Deployment"]:
        spec = deployment["spec"]["template"]["spec"]
        for container in spec.get("initContainers", []) + spec["containers"]:
            image = container["image"]
            if not image.startswith(OURS):
                continue
            if image not in names_of:
                names_of[image] = image_names(image)
            for env in container.get("env", []):
                name = env["name"]
                if name.startswith("TILO_") and not any(name in run_ for run_ in names_of[image]):
                    problems.append(f"{deployment['metadata']['name']}/{container['name']} sets {name}, "
                                    f"which nothing in {image.split('@')[0]} reads")
    return problems


class Pod:
    """One Deployment's pod as a podman pod with no network, its volumes under WORK."""

    def __init__(self, deployment: dict, configmaps: dict[str, dict], secrets_: Secrets, work: Path, step: str):
        self.name = deployment["metadata"]["name"]
        self.spec = deployment["spec"]["template"]["spec"]
        self.configmaps = configmaps
        self.secrets = secrets_
        self.work = work
        self.step = step
        self.pod = f"preflight-{step}-{self.name}"
        self.logs = work / "logs"
        self.logs.mkdir(parents=True, exist_ok=True)
        self.started: list[str] = []
        # The certificate each serving container's answers are verified against.
        self.trust: dict[str, Path | None] = {}
        # The emptyDir volumes this pod made empty already.
        self.emptied: set[str] = set()
        context = self.spec.get("securityContext", {})
        self.uid = context.get("runAsUser", 0)
        self.gid = context.get("runAsGroup", self.uid)

    def volume(self, volume: dict) -> Path:
        if "persistentVolumeClaim" in volume:
            path = self.work / "volumes" / volume["persistentVolumeClaim"]["claimName"]
        elif "secret" in volume:
            return self.secrets.path(volume["secret"]["secretName"])
        elif "configMap" in volume:
            name = volume["configMap"]["name"]
            map_ = self.configmaps.get(name)
            if map_ is None:
                die(f"{self.name} mounts the ConfigMap {name}, which no app makes")
            path = self.work / self.step / "configmaps" / name
            shutil.rmtree(path, ignore_errors=True)
            path.mkdir(parents=True)
            for key, value in (map_.get("data") or {}).items():
                (path / key).write_text(value)
            return path
        elif "emptyDir" in volume:
            # Empty when the pod starts, and shared by its containers from then on: an init
            # container leaves there what the others read.
            path = self.work / self.step / "empty" / self.name / volume["name"]
            if volume["name"] not in self.emptied:
                shutil.rmtree(path, ignore_errors=True)
                self.emptied.add(volume["name"])
        else:
            die(f"{self.name}: no stand-in for the volume {volume['name']}: {sorted(volume)}")
        path.mkdir(parents=True, exist_ok=True)
        return path

    def args(self, container: dict, serving: bool) -> list[str]:
        volumes = {v["name"]: v for v in self.spec.get("volumes", [])}
        out = ["--pod", self.pod, "--name", f"{self.pod}-{container['name']}"]
        security = container.get("securityContext", {})
        if security.get("readOnlyRootFilesystem"):
            out.append("--read-only")
        out += ["--cap-drop", "all"]
        for cap in security.get("capabilities", {}).get("add", []):
            out += ["--cap-add", cap]
        out += ["--user", f"{security.get('runAsUser', self.uid)}:{security.get('runAsGroup', self.gid)}"]
        for env in container.get("env", []):
            if "value" in env:
                value = str(env["value"])
            elif "fieldRef" in env.get("valueFrom", {}):
                value = self.pod
            elif "secretKeyRef" in env.get("valueFrom", {}):
                ref = env["valueFrom"]["secretKeyRef"]
                value = self.secrets.value(ref["name"], ref["key"])
            else:
                die(f"{self.name}/{container['name']}: no stand-in for {env['name']}")
            out += ["--env", f"{env['name']}={value}"]
        for mount in container.get("volumeMounts", []):
            host = self.volume(volumes[mount["name"]])
            if "subPath" in mount:
                host = host / mount["subPath"]
                host.mkdir(parents=True, exist_ok=True)
            mode = "ro" if mount.get("readOnly") else "rw"
            out += ["--volume", f"{host}:{mount['mountPath']}:{mode},z"]
        if not serving and container.get("command"):
            out += ["--entrypoint", json.dumps([str(c) for c in container["command"]])]
        out.append(container["image"])
        out += [str(a) for a in container.get("args", [])]
        return out

    def host_path(self, container: dict, path: str) -> Path | None:
        """Where PATH inside CONTAINER is on this machine, if a volume holds it."""
        volumes = {v["name"]: v for v in self.spec.get("volumes", [])}
        for mount in sorted(container.get("volumeMounts", []), key=lambda m: -len(m["mountPath"])):
            root = mount["mountPath"].rstrip("/") + "/"
            if path.startswith(root):
                host = self.volume(volumes[mount["name"]])
                if "subPath" in mount:
                    host = host / mount["subPath"]
                return host / path[len(root):]
        return None


    def env(self, container: dict) -> dict[str, str | None]:
        return {e["name"]: e.get("value") for e in container.get("env", [])}

    def server_config(self, container: dict) -> dict | None:
        """The server configuration CONTAINER reads (TILO_SERVER_CONFIG), when a ConfigMap of the
        manifests holds it."""
        path = self.env(container).get("TILO_SERVER_CONFIG")
        if not path:
            return None
        volumes = {v["name"]: v for v in self.spec.get("volumes", [])}
        for mount in container.get("volumeMounts", []):
            name = volumes[mount["name"]].get("configMap", {}).get("name")
            root = mount["mountPath"].rstrip("/") + "/"
            if not name or not (path == mount["mountPath"] or path.startswith(root)):
                continue
            key = mount.get("subPath") or path[len(root):]
            data = (self.configmaps.get(name) or {}).get("data") or {}
            if key not in data:
                die(f"{self.name}/{container['name']}: TILO_SERVER_CONFIG is {path}, which the ConfigMap {name} "
                    f"does not hold (it holds {sorted(data)})")
            return tomllib.loads(data[key])
        return None

    def self_signed(self, container: dict, cert: str, key: str, host: str) -> Path | None:
        """CERT (a path inside CONTAINER) on this machine, made here for HOST when the volume lacks
        it, with KEY beside it: production's tls container fetches it from Let's Encrypt, which no
        machine without a network reaches."""
        host_cert, host_key = self.host_path(container, cert), self.host_path(container, key)
        if not host_cert or not host_key:
            return None
        # A certificate an earlier step made for another name (the live pods' stand-in at the same
        # path) is made again for this one, as production's is the one for the name it serves.
        names = host_cert.exists() and run("openssl", "x509", "-in", str(host_cert), "-noout", "-checkhost", host,
                                           capture_output=True, check=False).stdout
        if not names or "does match" not in names:
            host_cert.parent.mkdir(parents=True, exist_ok=True)
            host_key.parent.mkdir(parents=True, exist_ok=True)
            run("openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes",
                "-days", "2", "-subj", f"/CN={host}", "-addext", f"subjectAltName=DNS:{host}",
                "-keyout", str(host_key), "-out", str(host_cert), capture_output=True)
            say(f"{self.name}/{container['name']}: a self-signed certificate for {host} stands in for {cert}")
        return host_cert

    def certificates(self, container: dict) -> None:
        """A certificate for each CONTAINER is told to serve and the volume lacks: its server
        configuration's web_tls files, and each *_TLS_CERT of its environment with its *_TLS_KEY."""
        files = web_tls_files(self.server_config(container) or {})
        if files:
            self.trust[container["name"]] = self.self_signed(
                container, files["chain"], files["key"], files.get("host") or "localhost")
        env = self.env(container)
        for name, cert in env.items():
            key = env.get(name[: -len("CERT")] + "KEY") if name.endswith("_TLS_CERT") else None
            if cert and key:
                self.self_signed(container, cert, key, "preflight")

    def listener(self, container: dict) -> tuple[Listener, str] | None:
        """Where CONTAINER is asked whether it is ready, and at which path: its readiness probe,
        else its server configuration's web UI, else what READY_WITHOUT_PROBE names."""
        ports = {p.get("name"): p["containerPort"] for p in container.get("ports", [])}
        probe = container.get("readinessProbe", {}).get("httpGet")
        if probe:
            return Listener("http", int(ports.get(probe["port"], probe["port"]))), probe.get("path", "/")
        config = self.server_config(container)
        if config is not None:
            listener = web_listener(config, self.trust.get(container["name"]))
            return (listener, "/mode") if listener else None
        if container["name"] in READY_WITHOUT_PROBE:
            port, path = READY_WITHOUT_PROBE[container["name"]]
            return Listener("http", int(ports.get(port, port))), path
        return None

    def state(self, container: dict) -> Path | None:
        """The Lounge's state directory on this machine: the one CONTAINER's TILO_WORKSPACES_STATE
        names, on the volume mounted there."""
        return self.host_path(container, self.env(container).get("TILO_WORKSPACES_STATE") or DEFAULT_STATE)

    def up(self) -> None:
        self.down()
        podman("pod", "create", "--name", self.pod, "--network", "none",
               "--userns", f"keep-id:uid={self.uid},gid={self.gid}")
        for container in self.spec.get("initContainers", []):
            if not container["image"].startswith(OURS):
                say(f"{self.name}: init container {container['name']} is not ours ({container['image']}): left out")
                continue
            say(f"{self.step} {self.name}: init {container['name']}")
            log = self.logs / f"{self.step}-{self.name}-{container['name']}.log"
            with log.open("w") as out:
                result = run(*PODMAN, "run", "--rm", *self.args(container, serving=False),
                             check=False, stdout=out, stderr=subprocess.STDOUT)
            if result.returncode != 0:
                die(f"{self.name}: init container {container['name']} exited {result.returncode}:\n{log.read_text()[-3000:]}")
        for container in self.spec["containers"]:
            if not container["image"].startswith(OURS):
                say(f"{self.name}: {container['name']} is not ours ({container['image'].split('@')[0]}): left out")
                continue
            serving = bool(container.get("ports"))
            self.certificates(container)
            podman("run", "-d", *self.args(container, serving=serving))
            self.started.append(container["name"])

    def pid(self) -> str:
        infra = podman("pod", "inspect", "-f", "{{.InfraContainerID}}", self.pod)
        return podman("inspect", "-f", "{{.State.Pid}}", infra)


    def get(self, listener: Listener, path: str, method: str = "GET") -> tuple[int, str]:
        result = run(*PODMAN, "unshare", "nsenter", f"--net=/proc/{self.pid()}/ns/net",
                     "curl", "-s", "-m", "5", "-X", method, "-w", "\n%{http_code}", *listener.curl(path),
                     capture_output=True, check=False)
        body, _, code = result.stdout.rpartition("\n")
        return (int(code) if code.isdigit() else 0), body

    def ready(self) -> dict[str, str]:
        """Each serving container's answer once it is ready; the pod's logs on a failure."""
        answers = {}
        for container in self.spec["containers"]:
            if container["name"] not in self.started or not container.get("ports"):
                continue
            asked = self.listener(container)
            if asked is None:
                continue
            listener, path = asked
            deadline = time.monotonic() + READY_SECS
            while True:
                state = podman("inspect", "-f", "{{.State.Status}}", f"{self.pod}-{container['name']}", check=False)
                if state != "running":
                    self.keep_logs()
                    log = self.logs / f"{self.step}-{self.name}-{container['name']}.log"
                    die(f"{self.step} {self.name}/{container['name']} stopped ({state}):\n{log.read_text()[-4000:]}")
                code, body = self.get(listener, path)
                if code == 200:
                    answers[container["name"]] = body.strip()
                    say(f"{self.step} {self.name}/{container['name']}: {path} answers {body.strip()[:200]} "
                        f"({listener.scheme}, {'verified for ' + listener.host if listener.cacert else 'unverified'})")
                    break
                if time.monotonic() > deadline:
                    self.keep_logs()
                    die(f"{self.step} {self.name}/{container['name']}: {path} did not answer 200 in {READY_SECS} s "
                        f"(last {code}); its log is {self.logs}")
                time.sleep(2)
        # A container of ours that serves nothing still has to keep running: one that exits makes
        # the pod unready in production.
        for name in self.started:
            state = podman("inspect", "-f", "{{.State.Status}}", f"{self.pod}-{name}", check=False)
            if state != "running":
                self.keep_logs()
                log = self.logs / f"{self.step}-{self.name}-{name}.log"
                die(f"{self.step} {self.name}/{name} is {state}, not running:\n{log.read_text()[-3000:]}")
        return answers

    def keep_logs(self) -> None:
        for name in self.started:
            result = run(*PODMAN, "logs", f"{self.pod}-{name}", check=False, capture_output=True)
            if result.returncode == 0:
                (self.logs / f"{self.step}-{self.name}-{name}.log").write_text(result.stdout + result.stderr)

    def down(self) -> None:
        self.keep_logs()
        podman("pod", "rm", "-f", "-t", "20", self.pod, check=False)




@dataclass(frozen=True)
class Identity:
    """Who the Lounge's server is, as it wrote it: its device's endpoint id and its person's user
    key (both from web-host.json, hex), and the ids of the workspaces whose records it keeps."""

    endpoint: str | None
    person: str | None
    workspaces: tuple[str, ...]


def web_host(state: Path) -> Path | None:
    """The web-host.json the server under STATE wrote: in its device's own state (state/), where
    the daemon keeps it, else wherever under STATE an earlier build kept it."""
    for root in (state / "state", state):
        found = sorted(root.rglob("web-host.json")) if root.is_dir() else []
        if found:
            return found[0]
    return None


def identity(state: Path) -> Identity:
    """The identity of the server whose state is STATE, read from the files it wrote there."""
    path = web_host(state)
    host = json.loads(path.read_text().strip().splitlines()[-1]) if path else {}
    endpoint = ((host.get("address") or {}).get("endpointAddr") or {}).get("id")
    key = (host.get("hostCert") or {}).get("user_public_key")
    workspaces = {record.stem for record in state.rglob("*.workspace")
                  if record.parent.name == "workspaces" and record.is_file()} if state.is_dir() else set()
    return Identity(endpoint, bytes(key).hex() if key else None, tuple(sorted(workspaces)))


def digest(tree: Path) -> dict[str, str]:
    """Every regular file under TREE, by its path in it, with the SHA-256 of what it holds."""
    out = {}
    for path in sorted(tree.rglob("*")):
        if path.is_file() and not path.is_symlink():
            out[str(path.relative_to(tree))] = hashlib.sha256(path.read_bytes()).hexdigest()
    return out


def shape(value):
    """VALUE's keys, nested, with what they hold left out: the form of a JSON document. A list is
    only a list: the addresses a host reaches depend on the network it starts in."""
    if isinstance(value, dict):
        return {key: shape(item) for key, item in value.items()}
    return [] if isinstance(value, list) else None


def env_of(docs: dict[str, list[dict]], deployment: str, container: str, name: str) -> str | None:
    for d in docs["Deployment"]:
        if d["metadata"]["name"] != deployment:
            continue
        for c in d["spec"]["template"]["spec"]["containers"]:
            if c["name"] == container:
                return next((e.get("value") for e in c.get("env", []) if e["name"] == name), None)
    return None


def relay_of(pods: list[Pod]) -> tuple[Pod, dict] | None:
    """The Lounge's pod and its server's container: the one of ours that serves."""
    pod = next((p for p in pods if p.name == "tilo-sh-relay"), None)
    if pod is None:
        return None
    container = next((c for c in pod.spec["containers"] if c["image"].startswith(OURS) and c.get("ports")), None)
    return (pod, container) if container else None


def pods_of(docs: dict[str, list[dict]], secrets_: Secrets, work: Path, name: str) -> list[Pod]:
    configmaps = {c["metadata"]["name"]: c for c in docs["ConfigMap"]}
    return [Pod(d, configmaps, secrets_, work, name) for d in docs["Deployment"]
            if any(c["image"].startswith(OURS) for c in d["spec"]["template"]["spec"]["containers"])
            and d["metadata"]["name"].startswith(("tilo-sh-relay", "tilo-api", "tilo-web"))]


def step(name: str, docs: dict[str, list[dict]], secrets_: Secrets, work: Path, same_host: bool) -> Identity | None:
    """Start DOCS' pods as step NAME until each answers, check what the web entry names of the
    Lounge's server against what that server wrote, and stop them. SAME_HOST: the web entry's
    host line must be the very one the server wrote, not only of its form. The server's identity,
    as it stands once its pods stopped."""
    pods = pods_of(docs, secrets_, work, name)
    relay = relay_of(pods)
    try:
        for pod in pods:
            pod.up()
        for pod in pods:
            pod.ready()
        if relay is None:
            return None
        pod, container = relay
        state = pod.state(container)
        written = web_host(state) if state else None
        if written is None:
            die(f"{name}: the Lounge's server wrote no web-host.json under its state ({state}), which the web "
                f"entry's and the API's host lines are copied from")
        printed = json.loads(written.read_text().strip().splitlines()[-1])
        for deployment, env_container, setting in (("tilo-web", "web-entry", "TILO_WEB_HOME_HOST_INFO"),
                                                   ("tilo-api", "api", "TILO_API_HOST")):
            pinned = env_of(docs, deployment, env_container, setting)
            if not pinned:
                continue
            pinned = json.loads(pinned)
            if shape(printed) != shape(pinned):
                die(f"{name}: {deployment}'s {setting} is not in the form this server prints:\n"
                    f"  pinned  {json.dumps(shape(pinned))}\n  printed {json.dumps(shape(printed))}")
            if same_host and printed != pinned:
                die(f"{name}: the server is not the host {deployment}'s {setting} names:\n"
                    f"  pinned  {json.dumps(pinned)}\n  printed {json.dumps(printed)}")
            say(f"{name}: {deployment}'s {setting} has the form the server prints"
                + (", and names this server" if same_host else ""))
        entry = env_of(docs, "tilo-web", "web-entry", "TILO_WEB_HOME_ENTRY")
        config = pod.server_config(container)
        if entry and config is not None:
            # The entry names the Lounge's workspace by id, which the server configuration keeps:
            # a web entry naming another turns every newcomer away.
            listener = web_listener(config, pod.trust.get(container["name"]))
            code, body = pod.get(listener, "/peer/v1/directory", method="POST") if listener else (0, "")
            listed = {w.get("entry", "").strip("/").rsplit("/", 1)[-1]
                      for w in json.loads(body).get("workspaces", [])} if code == 200 else set()
            named = entry.rstrip("/").rsplit("/", 1)[-1]
            if named not in listed:
                die(f"{name}: the web entry's TILO_WEB_HOME_ENTRY names workspace {named}, which this server "
                    f"does not list (it lists {sorted(listed)}): set it to the Lounge's entry")
            say(f"{name}: the web entry's TILO_WEB_HOME_ENTRY is the Lounge's entry ({named})")
    finally:
        for pod in pods:
            pod.down()
    return identity(state)


def state_of(docs: dict[str, list[dict]], secrets_: Secrets, work: Path) -> Path | None:
    """Where the Lounge's server of DOCS keeps its state on this machine."""
    relay = relay_of(pods_of(docs, secrets_, work, "plan"))
    return relay[0].state(relay[1]) if relay else None


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--infra", type=Path, required=True, help="tilo/infra's working tree, the release in it")
    parser.add_argument("--work", type=Path, required=True, help="where the volumes and logs are kept")
    parser.add_argument("--base", default="HEAD", help="the tilo/infra revision production runs (HEAD)")
    parser.add_argument("--state", type=Path, help="a copy of the relay's state volume to start on")
    parser.add_argument("--no-base", action="store_true", help="with --state: start the release on it directly")
    parser.add_argument("--live-only", action="store_true", help="run step 1 alone, before the release's pins exist")
    parser.add_argument("--live-ran", action="store_true", help="step 1 ran in --work (--live-only): go on from it")
    a = parser.parse_args()
    infra, work = a.infra.resolve(), a.work.resolve()
    if not a.live_ran:
        shutil.rmtree(work, ignore_errors=True)
        work.mkdir(parents=True)
    secrets_ = Secrets(infra, work)
    volume = work / "volumes" / "tilo-sh-relay-state"
    if a.state and not a.live_ran:
        say(f"the relay's volume starts as a copy of {a.state}")
        shutil.copytree(a.state, volume, symlinks=True)
    live_state = None
    if not a.no_base:
        base = render(tree_at(infra, a.base, work / "base-tree"))
        live_state = state_of(base, secrets_, work)
        if not a.live_ran:
            step("live", base, secrets_, work, same_host=bool(a.state))
    if a.live_only:
        return

    release = render(infra)
    problems = unread_settings(release)
    if problems:
        die("the release's manifests set what its images do not read:\n  " + "\n  ".join(problems))
    say("every TILO_* setting the manifests give is one its image reads")

    release_state = state_of(release, secrets_, work)
    if release_state is None:
        die("the release runs no Lounge server")
    # A release whose server keeps its state where the live one did upgrades it; one whose server
    # keeps it elsewhere starts afresh beside it.
    fresh = live_state != release_state if live_state else not release_state.exists()
    kept = identity(release_state) if not fresh else None
    left = digest(live_state) if fresh and live_state and live_state.exists() else None
    first = step("release", release, secrets_, work, same_host=bool(a.state) and not fresh)
    again = step("restart", release, secrets_, work, same_host=bool(a.state) and not fresh)
    if not first or not first.endpoint or not first.person:
        die(f"the release's server names no endpoint or person in its web-host.json: {first}")
    # The endpoint id is the Lounge's address: the web entry and the API server dial it and the VM
    # hosts take work from it. A server that is another one after a restart is reached by none.
    if again != first:
        die(f"the release's server is another one after a restart:\n  before {first}\n  after  {again}")
    if kept is not None and kept.endpoint:
        lost = set(kept.workspaces) - set(first.workspaces)
        if (kept.endpoint, kept.person) != (first.endpoint, first.person) or lost:
            die(f"the Lounge is not itself across the upgrade:\n  before {kept}\n  after  {first}")
        say(f"the release serves the live server's state as that server ({first.endpoint}), "
            f"with every workspace it kept ({', '.join(first.workspaces)})")
    if left is not None:
        now = digest(live_state)
        changed = sorted(path for path in left.keys() | now.keys() if left.get(path) != now.get(path))
        if changed:
            die(f"the release changed {len(changed)} files of the live server's state in {live_state}, which it "
                f"starts beside, not on: {changed[:20]}")
        say(f"the release starts afresh in {release_state}, and the {len(left)} files the live server left in "
            f"{live_state} are as they were")
    say(f"the release's server is {first.endpoint}, for the person {first.person}, keeping the workspaces "
        f"{', '.join(first.workspaces)}, and is the same server after a restart")


if __name__ == "__main__":
    main()
