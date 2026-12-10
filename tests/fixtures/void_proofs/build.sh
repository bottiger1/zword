#!/bin/sh
# Builds the void_proofs fixtures (see README.md). zig 0.17.1.
# Usage: build.sh [outdir]. libc.so.6 is an empty stub, used at link time
# only, for the DT_NEEDED entry glibc images have; it is not kept.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
zig c++ -target x86_64-linux-gnu -O2 -fPIC -ffunction-sections -c -o "$tmp/icf.o" "$here/icf_void.cpp"
zig ld.lld -shared --icf=all -s -o "$out/icf_s.so" "$tmp/icf.o"
printf '' > "$tmp/empty.c"
zig cc -target x86_64-linux-gnu -c -o "$tmp/empty.o" "$tmp/empty.c"
zig ld.lld -shared -soname libc.so.6 -o "$tmp/libc.so.6" "$tmp/empty.o"
zig c++ -target x86_64-linux-gnu -O2 -fPIC -ffunction-sections -c -o "$tmp/icf_ctor.o" "$here/icf_ctor.cpp"
zig ld.lld -shared --icf=all -s -o "$out/icf_ctor_s.so" "$tmp/icf_ctor.o" "$tmp/libc.so.6"
zig cc -target x86_64-linux-gnu -O2 -fPIC -shared -o "$out/returned_arg.so" "$here/returned_arg.c"
zig cc -target x86_64-windows-gnu -O2 -shared -o "$out/returned_arg.dll" "$here/returned_arg.c"
rm -f "$out/returned_arg.pdb" "$out/returned_arg.lib"
for f in volatile_drop volatile_drop_lifecycle lifecycle_reltab first_function; do
    zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -o "$out/$f.so" "$here/$f.c"
done
