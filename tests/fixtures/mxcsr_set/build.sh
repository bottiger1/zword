#!/bin/sh
# Compile csr.c into csr.so (x86-64 ELF) and csr.dll (x86-64 PE): a
# conversion after LDMXCSR sets round toward zero, and one without. Needs
# zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-O2 -nostdlib -s"
zig cc -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/csr.so" "$here/csr.c"
zig cc -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry -o "$out/csr.dll" "$here/csr.c"
rm -f "$out/csr.lib" "$out/csr.pdb"
