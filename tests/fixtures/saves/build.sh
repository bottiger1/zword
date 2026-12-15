#!/bin/sh
# Build the fixtures of this directory:
# - saves.so, an x86-64 ELF shared object assembled from saves.s with zig
#   (checked with 0.17.1);
# - saves_gcc.so (gcc, frame pointers kept), saves_clang.so (clang) and
#   saves_gcc_o0.so (gcc -O0, every local kept in the frame) from saves.c.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -shared -nostdlib -Wl,--build-id=none \
    -o "$out/saves.so" "$here/saves.s"
gcc -O2 -fno-omit-frame-pointer -fPIC -shared -nostdlib -fno-stack-protector \
    -fcf-protection=none -Wl,--build-id=none -o "$out/saves_gcc.so" "$here/saves.c"
clang -O2 -fPIC -shared -nostdlib -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -o "$out/saves_clang.so" "$here/saves.c"
gcc -O0 -fPIC -shared -nostdlib -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -o "$out/saves_gcc_o0.so" "$here/saves.c"
