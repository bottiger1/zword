#!/bin/sh
# Assemble results_pe.s into results.exe (x86-64 PE) and results_elf.s into
# results.so (x86-64 ELF shared object). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/results.exe" "$here/results_pe.s"
# The linker writes the time into the COFF header; zero it so the build
# is reproducible.
pe=$(od -An -tu4 -j60 -N4 "$out/results.exe" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/results.exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/results.so" "$here/results_elf.s"
