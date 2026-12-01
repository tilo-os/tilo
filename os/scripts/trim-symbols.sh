#!/usr/bin/bash
# Drop the symbols no backtrace reads from the programs an image ships, keeping every function's.
#
#   trim-symbols.sh DIR|FILE...    every ELF file directly in each DIR, and each FILE
#
# Release binaries keep their symbol table (Cargo.toml's `strip = "debuginfo"`): the session's
# crash log, tilo-liveness and the allocation-site report name each frame's function from it. Of
# that table, the local data and label symbols name nothing a frame is in: statics and their GOT
# entries, tracing callsites, exception-table labels and source file names. They were 600,000 of
# the session's 1.37 million symbols and a fifth of the image's program bytes. This removes those
# (`OBJECT`, `NOTYPE` and `FILE` locals) and leaves every `FUNC` symbol, global or local, as it was,
# so a backtrace names the same functions. The dynamic symbol table, which the loader reads, is a
# separate table and is not touched.
set -euo pipefail

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

trim() {
    local bin=$1 list
    list=$work/$(basename -- "$bin").$$.$RANDOM
    # The names of the local data and label symbols, less any a function also has: objcopy drops
    # every symbol of a name, and no function may lose its own.
    readelf -sW -- "$bin" | awk '
        NF >= 8 && $4 == "FUNC" { keep[$8] = 1; next }
        NF >= 8 && $5 == "LOCAL" && ($4 == "OBJECT" || $4 == "NOTYPE" || $4 == "FILE") { drop[$8] = 1 }
        END { for (name in drop) if (!(name in keep)) print name }
    ' >"$list"
    [[ -s $list ]] || return 0
    objcopy --strip-symbols="$list" -- "$bin" "$list.out"
    # The trim's one promise, checked on its output: every function a frame can be in keeps its name.
    local before after
    before=$(readelf -sW -- "$bin" | awk '$4 == "FUNC"' | wc -l)
    after=$(readelf -sW -- "$list.out" | awk '$4 == "FUNC"' | wc -l)
    if [[ $before != "$after" ]]; then
        printf 'trim-symbols: %s kept %s of its %s function symbols\n' "$bin" "$after" "$before" >&2
        return 1
    fi
    chmod --reference="$bin" -- "$list.out"
    mv -f -- "$list.out" "$bin"
    rm -f -- "$list"
}

files=()
for arg in "$@"; do
    if [[ -d $arg ]]; then
        for bin in "$arg"/*; do
            [[ -f $bin && ! -L $bin ]] || continue
            # ELF by its magic, as verify-elf-hardening.sh reads it.
            [[ $(head -c4 -- "$bin" | od -An -tx1 | tr -d ' \n') == 7f454c46 ]] || continue
            files+=("$bin")
        done
    else
        files+=("$arg")
    fi
done
for bin in "${files[@]}"; do
    trim "$bin" &
    # A program's table is read whole; a few at once keep the build's memory bounded.
    while (($(jobs -rp | wc -l) >= 8)); do wait -n; done
done
while (($(jobs -rp | wc -l) > 0)); do wait -n; done
