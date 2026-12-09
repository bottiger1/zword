#!/bin/sh
# Compile parse.c into parse.so (x86-64 ELF) and parse.dll (x86-64 PE).
# Needs zig (checked with 0.17.1). strlen stays undefined on ELF and is
# imported from an import library on PE, as a program linked against the
# C library has it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
flags="-O2 -fvisibility=hidden -fno-builtin -fno-vectorize -fno-slp-vectorize -nostdlib -s"
zig cc -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/parse.so" "$here/parse.c"
cat > "$scratch/libc.def" <<'DEF'
LIBRARY msvcrt.dll
EXPORTS
    strlen
DEF
zig dlltool -m i386:x86-64 -d "$scratch/libc.def" -l "$scratch/libc.a"
zig cc -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry \
    -o "$out/parse.dll" "$here/parse.c" "$scratch/libc.a"
rm -f "$out/parse.lib" "$out/parse.pdb"
