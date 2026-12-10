#!/bin/sh
# Assemble proofs_pe.s into proofs.exe (x86-64 PE) and proofs_elf.s into
# proofs.so (x86-64 ELF shared object). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/proofs.exe" "$here/proofs_pe.s" -lkernel32
# The linker writes the time into the COFF header; zero it so the build
# is reproducible.
pe=$(od -An -tu4 -j60 -N4 "$out/proofs.exe" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/proofs.exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/proofs.so" "$here/proofs_elf.s"
