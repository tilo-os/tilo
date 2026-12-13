# Self-hosting a workspace host

A [host](hosts.md) keeps workspaces online. `tilo.sh` is our hosted service, and the same server
software runs on hardware you control — only the endpoint URL changes.

## Pointing clients at your host

| Client | Configuration |
| :--- | :--- |
| **SDKs** | `TILO_API_URL` environment variable, or `Tilo(url="…")` / `new Tilo({ url: "…" })` |
| **CLI** | `tilo login` to your host, or a key file (`--key-file`) |
| **MCP agents** | `<host>/mcp` (all workspaces) or `<host>/w/<workspace>/mcp` (single workspace) |

API keys are tied to your identity rather than a single server, so the same key works against any
host storing your workspaces.

## 1. One-command OCI container (`os/containers/tilo-server`)

The fastest way to run an always-on host on any Linux, macOS, or Windows machine with Docker or
Podman. The image runs non-root (`10001:10001`), uses named volumes (no manual `mkdir`/`chmod`),
and ships a built-in health check.

1. On a computer that holds your identity, mint a one-time enrollment ticket:

   ```sh
   tilo device add --server
   ```

2. From [`os/containers/tilo-server/`](../../os/containers/tilo-server/README.md), start the server:

   ```sh
   TILO_TICKET='tilo1.…' docker compose up -d
   ```

   (`podman compose up -d` works identically.)

Add optional Compose profiles when you need them:

- **`--profile web`** — pairs `tilo-server` with `web-entry` (`registry.tilo.so/tilo/web-entry:latest`)
  on port `8080`, serving the unified client-side Web Shell and `/tilolang-web/*`.
- **`--profile api`** — pairs `tilo-server` with `tilo-api` (`registry.tilo.so/tilo/api:latest`)
  on port `8081`, serving self-hosted MCP (`/mcp`) and REST (`/v1`).

See [`os/containers/tilo-server/README.md`](../../os/containers/tilo-server/README.md) for standalone
`docker run` / `podman run` commands, environment variables (`TILO_TLS_CERT`, `TILO_TLS_KEY`,
`TILO_DOMAIN`, `TILO_WEB_ENTRY`), and backup guidance.

## 2. Full Tilo Server OS (`tilo-host`)

For a dedicated home server, bare-metal machine, or VM, run the full signed Tilo Server OS image
(`registry.tilo.so/tilo/tilo-host`). It includes everything in the container deployment plus:

- Immutable `bootc` OS updates and Secure Boot verification.
- Hosted Linux VMs / KVM guest sandboxes for workspace terminals and hosted browsers (requires `/dev/kvm`).

## 3. Local development checkout (`cargo daemon` + `cargo web`)

When developing from a checkout of the repository, run the plain Rust binaries directly on loopback
— no containers, no Caddy, no wrapper stack:

```sh
git clone https://code.tilo.so/tilo/tilo
cd tilo
cargo daemon                                # starts an isolated tilo-runtime daemon on loopback
cargo web                                   # builds and serves the Web Shell at http://127.0.0.1:24190
```

`cargo daemon` prints the `TILO_RUNTIME_PROFILE` and `TILO_IDENTITY_ROOT` exports that point
`tilo`, the SDKs, and agents at it (use `cargo daemon --stop` to end it). Pass `--host-origin URL`
to `cargo web` to advertise a backend origin in `/entry.json`, and press Ctrl-C to stop it.

## What is not there yet

- **Webhooks.** A host tells you what happened over the [event stream](events.md) it serves.
  Nothing calls your server.
- **A hosted Browser needs a machine with KVM.** Running pages in a workspace's own Linux machine
  requires `/dev/kvm` (included in `tilo-host`); without KVM, workspaces, sync, keys, the Web Shell,
  and the API work, while hosted Browser and VM commands do not.

## Where next

- [Hosts](hosts.md): what a host keeps, and one host versus several.
- [Quickstart](quickstart.md): the same steps against tilo.sh.
- [Tilo server container README](../../os/containers/tilo-server/README.md): full Compose and env-var reference.
