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
# The shapes of more_elf.s, returns_elf.s, forwards_elf.s, pads_elf.s,
# chains_elf.s, guards_elf.s, pops_elf.s, mixed_elf.s, kept_elf.s, split_elf.s,
# probe_pe.s, slots_pe.s and wfloat_pe.s (see README.md).
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/more.so" "$here/more_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/returns.so" "$here/returns_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/forwards.so" "$here/forwards_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s \
    -Wl,--build-id=none -o "$out/pads.so" "$here/pads_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/chains.so" "$here/chains_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/guards.so" "$here/guards_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/pops.so" "$here/pops_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/mixed.so" "$here/mixed_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/kept.so" "$here/kept_elf.s"
zig cc -target x86_64-linux-gnu -shared -nostdlib -s -Wl,--build-id=none \
    -o "$out/split.so" "$here/split_elf.s"
tmp=$(mktemp -d)
zig dlltool -m i386:x86-64 -d "$here/probe_ntdll.def" -l "$tmp/libntdll_probe.a"
zig dlltool -m i386:x86-64 -d "$here/slots_other.def" -l "$tmp/libother_slots.a"
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/probe.exe" "$here/probe_pe.s" "$tmp/libntdll_probe.a"
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/slots.exe" "$here/slots_pe.s" "$tmp/libntdll_probe.a" \
    "$tmp/libother_slots.a"
rm -rf "$tmp"
zig cc -target x86_64-windows-gnu -shared -nostdlib -Wl,--entry=entry -s \
    -o "$out/wfloat.dll" "$here/wfloat_pe.s" "$here/wfloat_ext_pe.s"
rm -f "$out/wfloat_pe.lib" "$out/wfloat.lib"
for exe in probe.exe slots.exe wfloat.dll; do
    pe=$(od -An -tu4 -j60 -N4 "$out/$exe" | tr -d ' ')
    printf '\000\000\000\000' |
        dd of="$out/$exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
done
