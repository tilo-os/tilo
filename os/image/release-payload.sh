# shellcheck shell=bash
# Sourced by build-layer.sh in the release packaging VM. The same source
# signed by a different key has a different package id, even for identical
# bytes. Keep each publisher's key local to this pair of builds.

# The app store and the runtime both consume apps-payload. Build it once
# per pass and give both targets that exact image, even with --no-cache.
# Keep the added context local so the next pass starts from its own inputs.
pack_release_payload() {
  local image=localhost/tilo-image:apps-payload id given=$given
  local -a layer_args=("${layer_args[@]}")
  phase build-apps-payload
  build_target payload apps-payload "$given"
  id=$(podman image inspect --format '{{.Id}}' "$image")
  layer_args+=(--build-context "apps-payload=container-image://$id")
  given+=apps-payload,
  export_targets payload "$1"
}

pack_release_pair() (
  local keys publisher
  keys=$(mktemp -d /dev/shm/tilo-publishers.XXXXXXXX)
  trap 'rm -rf -- "$keys"' EXIT
  for publisher in apps runtime browser; do
    python3 -I -c 'import json, secrets; print(json.dumps({"secret_key_hex": secrets.token_hex(32)}))' > "$keys/$publisher"
  done
  # Secret mounts are absent from Podman's cache key. Neither pass
  # may reuse a layer signed with a previous guest's public identity.
  layer_args+=(--no-cache)
  publisher_secrets "$keys/apps" "$keys/runtime" "$keys/browser"
  pack_release_payload "$os/release-payload"

  # Start from the independent compile, including its own Chromium host.
  export TILO_COMPILED=$os/recompiled-apps TILO_CHROMIUM_ENGINE=$os/recompiled-chromium
  pack_release_payload "$os/recompiled-payload"
)
