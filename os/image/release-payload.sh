# shellcheck shell=bash
# Sourced by build-layer.sh in the release packaging VM. The same source
# signed by a different key has a different package id, even for identical
# bytes. Keep each publisher's key local to this pair of builds.
pack_release_pair() (
  local keys publisher cold=$os/recompiled-release
  keys=$(mktemp -d /dev/shm/tilo-publishers.XXXXXXXX)
  trap 'rm -rf -- "$keys"' EXIT
  for publisher in apps runtime browser; do
    python3 -I -c 'import json, secrets; print(json.dumps({"secret_key_hex": secrets.token_hex(32)}))' > "$keys/$publisher"
  done
  # Secret mounts are absent from Podman's cache key. Neither pass
  # may reuse a layer signed with a previous guest's public identity.
  layer_args+=(--no-cache)
  publisher_secrets "$keys/apps" "$keys/runtime" "$keys/browser"
  export_targets payload "$os/release-payload"

  # Start from the independent compile, including its own Chromium host.
  export TILO_COMPILED=$scratch/recompiled-apps TILO_CHROMIUM_ENGINE=$cold
  bash os/image/compile.sh --apps "$cold" "$TILO_COMPILED"
  export_targets payload "$os/recompiled-payload"
)
