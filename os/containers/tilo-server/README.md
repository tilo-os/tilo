# Tilo server container

Run an always-on, authenticated Tilo workspace server on any Linux, macOS, or Windows host with Docker or Podman. The image runs non-root (`10001:10001`), uses named volumes so no manual `mkdir`/`chmod` is required, and ships a built-in health check.

## Quickstart (Docker Compose / Podman Compose)

1. On a computer that holds your Tilo identity, mint a one-time enrollment ticket (valid for 10 minutes, one use):

   ```sh
   tilo device add --server
   ```

2. Start the server with that ticket:

   ```sh
   TILO_TICKET='tilo1.…' docker compose up -d
   ```

   (`podman compose up -d` works identically.)

The container spends the ticket once on first start, saves its scoped device key and login to the `tilo-identity` volume, generates `/etc/tilo/server.toml` on `tilo-config`, and starts `tilo-runtime`. Subsequent restarts ignore `TILO_TICKET`. No user-root private key ever enters the container.

### Optional profiles: Web Shell (`web`) and MCP/REST API (`api`)

`tilo-runtime` stays focused on workspace sync and peer endpoints (HTTPS + WebTransport on `8443/tcp` + `8443/udp`, Iroh on `4433/udp`). Pair it with optional Compose profiles when you want browser access or an agent API:

- **Web Shell (`--profile web`)** — adds `web-entry` (`registry.tilo.so/tilo/web-entry:latest`) on port `8080`, serving the unified client-side Web Shell and `/tilolang-web/*`:

  ```sh
  TILO_TICKET='tilo1.…' docker compose --profile web up -d
  ```

- **MCP & REST API (`--profile api`)** — adds `tilo-api` (`registry.tilo.so/tilo/api:latest`) on port `8081`, serving `/mcp` and `/v1`:

  ```sh
  TILO_API_ORIGIN=https://api.example.com \
  TILO_API_WEB_ENTRY=https://tilo.example.com \
  TILO_API_HOST='{"hostCert":...}' \
    docker compose --profile api up -d
  ```

- **Both together:** `docker compose --profile web --profile api up -d`.

## Standalone `docker run` / `podman run`

```sh
docker run -d --name tilo-server --restart unless-stopped \
  -e TILO_TICKET='tilo1.…' \
  -e TILO_DEVICE_NAME='Home server' \
  -p 8443:8443/tcp \
  -p 8443:8443/udp \
  -p 4433:4433/udp \
  -v tilo-config:/etc/tilo \
  -v tilo-identity:/var/lib/tilo \
  -v tilo-server-state:/var/lib/tilo-server \
  registry.tilo.so/tilo/tilo-server:latest
```

Replace `docker` with `podman` on Podman hosts. Because the image pre-creates `/etc/tilo`, `/var/lib/tilo`, and `/var/lib/tilo-server` owned by `10001:10001` (`0700`), fresh named volumes work out of the box with no host permission setup.

## Configuration

On first start (when `/etc/tilo/server.toml` does not exist yet), `tilo-home-peer` generates `server.toml` from environment variables:

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `TILO_TICKET` | *(required on empty volume)* | One-time enrollment ticket from `tilo device add --server`. |
| `TILO_DEVICE_NAME` | `Home server` | Label shown for this server on your other devices. |
| `TILO_WEB_LISTEN` | `0.0.0.0:8443` | Address for HTTPS (TCP) and WebTransport/HTTP3 (UDP) peer endpoints. |
| `TILO_WEB_PLAIN_LISTEN` | *(unset)* | Optional loopback plain-HTTP listener (e.g. `127.0.0.1:8088`) behind a local reverse proxy. |
| `TILO_WEB_ENTRY` | *(unset)* | Origin of your `web-entry` Web Shell (e.g. `https://tilo.example.com/`), announced in share links. |
| `TILO_TLS_CERT` | *(unset)* | Path to PEM certificate chain inside the container (writes `[web_tls.files]`). |
| `TILO_TLS_KEY` | *(unset)* | Path to PEM private key inside the container (required with `TILO_TLS_CERT`). |
| `TILO_DOMAIN` | *(unset)* | Public hostname for `[web_tls.files].host` (e.g. `server.example.com`). |

### TLS and custom domains

By default (`web_tls = "local"`), the server issues a certificate from your personal local CA. Your own Tilo devices trust it automatically; public browsers do not.

To serve over a public domain with a trusted certificate (e.g. Let's Encrypt), mount your PEM chain and private key into the container and set `TILO_TLS_CERT`, `TILO_TLS_KEY`, and `TILO_DOMAIN` (or edit `/etc/tilo/server.toml` directly; see [`server.toml.example`](server.toml.example)).

## Persistence and health checks

- **`tilo-server-state`** (`/var/lib/tilo-server`): CRDT snapshots, offline pending queues, metrics, and the stable Iroh endpoint secret. Back this volume up together with `tilo-config`.
- **`tilo-identity`** (`/var/lib/tilo`): scoped device key, certificate, and login. Protect separately; restore rather than recreate after a failure.
- **`tilo-config`** (`/etc/tilo`): `server.toml`.
- **Health check**: `tilo-home-peer --healthcheck` runs `tilo status --daemon` with the daemon's exact environment (`HOME`, `TILO_IDENTITY_ROOT`, `XDG_STATE_HOME`, `TILO_RUNTIME_PROFILE`). It starts nothing and reports healthy only when the daemon responds.

## Trust and members

The generated configuration uses `trust_policy = { kind = "allow_matching_user" }`, so your other certified devices connect automatically. Workspace authority travels signed by the owner identity.

## OCI container vs. Tilo Server OS (`tilo-host`)

| Capability | OCI container (`tilo-server`) | Tilo Server OS (`tilo-host`) |
| :--- | :--- | :--- |
| **Setup** | One command (`docker compose up -d`) on any existing Linux/macOS/Windows host | Dedicated machine or VM booted from `registry.tilo.so/tilo/tilo-host` |
| **Workspace sync, offline queue, HTTPS/WebTransport** | Yes | Yes |
| **Optional Web Shell & MCP/REST API** | Yes (`--profile web`, `--profile api`) | Yes |
| **Immutable bootc OS updates & Secure Boot** | Host-managed | Built-in |
| **Hosted Linux VMs / KVM guest sandboxes** | Not included | Built-in (requires KVM) |
