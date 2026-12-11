#!/bin/sh
# Compile targs.c into targs.so and targs_plt.so (x86-64 ELF; the second
# calls through its PLT) and targs.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fomit-frame-pointer -shared -fPIC -nostdlib -s \
    -o "$out/targs.so" "$here/targs.c"
zig cc -target x86_64-linux-gnu -O2 -fomit-frame-pointer -shared -fPIC -nostdlib -s -DVIA_PLT \
    -o "$out/targs_plt.so" "$here/targs.c"
zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/targs.dll" "$here/targs.c"
rm -f "$out/targs.lib" "$out/targs.pdb"
