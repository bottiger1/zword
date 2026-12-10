#!/bin/sh
# Compile ctails.c into ctails.so (x86-64 ELF) and ctails.dll (x86-64 PE),
# and assemble the hand-written counter-cases parts_elf.s, parts_pe.s and
# part_reads_pe.s.
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fomit-frame-pointer -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/ctails.so" "$here/ctails.c"
zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/ctails.dll" "$here/ctails.c"
rm -f "$out/ctails.lib" "$out/ctails.pdb"
zig cc -target x86_64-linux-gnu -shared -fPIC -nostdlib -s \
    -o "$out/parts.so" "$here/parts_elf.s"
zig cc -target x86_64-linux-gnu -shared -fPIC -nostdlib \
    -o "$out/parts_sym.so" "$here/parts_elf.s"
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/parts.exe" "$here/parts_pe.s"
# The linker writes the time into the COFF header; zero it so the build
# is reproducible.
pe=$(od -An -tu4 -j60 -N4 "$out/parts.exe" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/parts.exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
zig cc -target x86_64-windows-gnu -shared -nostdlib -Wl,--entry=entry -s \
    -o "$out/part_reads.dll" "$here/part_reads_pe.s"
rm -f "$out/part_reads.lib" "$out/part_reads.pdb"
pe=$(od -An -tu4 -j60 -N4 "$out/part_reads.dll" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/part_reads.dll" bs=1 seek=$((pe + 8)) conv=notrunc status=none
