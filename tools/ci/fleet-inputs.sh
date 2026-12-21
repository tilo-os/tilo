# Source from the repository root before Cargo. Both catalogue build scripts
# watch individual manifests and surfaces. Give Cargo the entry names too,
# so it detects additions and removals without watching all app sources.
TILO_FLEET_ENTRY_NAMES=$(bash -O nullglob -O dotglob -c 'printf "%q " apps/*/fleet.json apps/tl/*/fleet.json')
export TILO_FLEET_ENTRY_NAMES
