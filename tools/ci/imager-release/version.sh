# Source from the repository root. Unsigned t jobs have no T_REF. Build the
# candidate from the reviewed manifest and bind it to the protected tag
# before any signing or publication. Never manufacture a trusted reference.
TILO_VERSION=$(python3 -I -c 'import tomllib
with open("apps/imager/Cargo.toml", "rb") as manifest:
    print(tomllib.load(manifest)["package"]["version"])') || exit 1
[[ $TILO_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
  echo "Imager needs a MAJOR.MINOR.PATCH version" >&2
  exit 1
}
TILO_INSTALLER_RELEASE_TAG=imager-v$TILO_VERSION
if [[ ${1:-} == require-tag && ${T_REF:-} != "tag:$TILO_INSTALLER_RELEASE_TAG" ]]; then
  echo "Signing requires tag $TILO_INSTALLER_RELEASE_TAG for this Imager version" >&2
  exit 1
fi
export TILO_VERSION TILO_INSTALLER_RELEASE_TAG
