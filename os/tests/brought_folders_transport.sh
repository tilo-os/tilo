#!/usr/bin/env bash
# The installer unpacks the folders a person brought, when the medium holds them
# whole, and keeps nothing of a stream cut short.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
helper="$repo_root/os/usr/libexec/tilo-install-brought-folders"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/old/Users/ada/Documents/Taxes"
printf '%%PDF-1.7' > "$work/old/Users/ada/Documents/Taxes/2025.pdf"
printf 'Windows\n' > "$work/old/brought-from"
ln -s /etc/shadow "$work/old/Users/ada/Documents/shadow"
tar -C "$work/old" -cf "$work/folders.tar" .
length="$(stat -c %s "$work/folders.tar")"
digest="$(sha256sum "$work/folders.tar" | awk '{print $1}')"
# The medium: the image, the stream, and what follows it.
head -c 4096 /dev/zero > "$work/medium"
cat "$work/folders.tar" >> "$work/medium"
head -c 4096 /dev/zero >> "$work/medium"
printf '4096 %s %s\n' "$length" "$digest" > "$work/note"

home="$work/var/home/you"
"$helper" "$work/note" "$work/medium" "$home" /var/home/you > "$work/said"
brought="$home/.local/share/tilo/brought"
test "$(cat "$brought/Users/ada/Documents/Taxes/2025.pdf")" = '%PDF-1.7'
test "$(cat "$brought/brought-from")" = Windows
test ! -e "$brought/Users/ada/Documents/shadow" && test ! -L "$brought/Users/ada/Documents/shadow"
grep -q 'the first start offers them' "$work/said"

# A stream cut short is kept nowhere, and the person is told what to do.
home="$work/cut/var/home/you"
printf '4096 %s %s\n' "$length" "$(printf x | sha256sum | awk '{print $1}')" > "$work/bad-note"
"$helper" "$work/bad-note" "$work/medium" "$home" /var/home/you > "$work/said"
test ! -e "$home/.local/share/tilo/brought"
test -z "$(find "$home/.local/share/tilo" -mindepth 1)"
grep -q 'not written whole' "$work/said"
grep -q 'with the migration' "$work/said"

# A medium that is gone says so.
"$helper" "$work/note" "" "$home" /var/home/you > "$work/said"
grep -q 'not on an attached medium' "$work/said"
echo ok
