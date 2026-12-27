#!/usr/bin/env bash
# Exercise the real publisher and Linux download instructions against a
# miniature immutable package store, interrupting each stage in turn.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
export PATH="$tmp:$PATH" STORE="$tmp/packages" TILO_PACKAGES_TOKEN=test
export T_COMMIT=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
export board=test
cat > curl <<'CURL'
#!/usr/bin/env bash
set -euo pipefail
method=GET output=/dev/stdout format=
while (($#)); do
  case $1 in
    -o|--output) output=$2; shift ;;
    -w|--write-out) format=$2; shift ;;
    -X|--request) method=$2; shift ;;
    --upload-file) file=$2; shift ;;
    -H|--header|--retry) shift ;;
    -*) ;;
    *) path=$STORE/${1##*/generic/} ;;
  esac
  shift
done
case $method in
  GET)
    code=404
    if [[ -f $path ]]; then cat "$path" > "$output"; code=200; fi ;;
  DELETE)
    rm -rf -- "$path"
    code=204 ;;
  PUT)
    mkdir -p "$(dirname "$path")"
    # Hold the VM disk open until the flash image arrives. A serial upload
    # would leave the second worker idle for the duration of both disks.
    if [[ $path == */tilo-vm-test.qcow2 && -z ${FAIL:-} ]]; then
      timeout 5 bash -c 'until [[ -f $1 ]]; do sleep 0.02; done' _ "${path%/*}/tilo-dev-test.img.zst"
    fi
    if [[ -e $path ]]; then code=409
    elif [[ $path == */tilo-vm-disk-latest/* && ${path##*/} == "${FAIL:-}" ]]; then code=500
    else cp "$file" "$path"; code=201
    fi ;;
esac
if [[ -n $format ]]; then printf '%s' "$code"; fi
CURL
chmod +x curl
image=tilo-dev-test.img
base=$STORE/tilo-vm-disk-latest/aarch64-test
lock=$STORE/tilo-vm-disk-lock/aarch64-test
mkdir -p "$base" media
printf '%s\n' "$T_COMMIT" > media/revision
printf 'disk' > disk
prepare() {
  printf '%s' "$1" > "$image"
  sha256sum "$image" > "media/$image.sha256"
  zstd -qf "$image" -o "media/$image.zst"
  (cd media && sha256sum revision "$image.sha256" "$image.zst" > SHA256SUMS)
}
publish() {
  bash "$root/tools/ci/publish/board-download.sh" test disk media
}
sed -n '/^  base="https:.*tilo-vm-disk-latest/,/^)/p' "$root/os/hardware/README.md" | sed '$d' > download
verify() {
  local dest
  dest=$(mktemp -d)
  (cd "$dest" && bash -eu "$tmp/download")
  [[ $(<"$dest/$image") == "$1" ]]
}
prepare original
cp media/* "$base/"
prepare second
for file in "$image.zst" SHA256SUMS revision generation; do
  if FAIL=$file publish; then exit 1; fi
  [[ ! -e $lock ]]
  verify original
done
publish
verify second
prepare third
mkdir -p "$lock"
cp media/revision "$lock/"
if publish; then exit 1; fi
[[ -f $lock/revision ]]
rm -r "$lock"
if FAIL=generation publish; then exit 1; fi
verify second
publish
verify third
publish
[[ $(<"$base/generation") == "2 $T_COMMIT" ]]
