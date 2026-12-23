#!/bin/sh
# Build the images of this directory from twice.c, stripped, with the C
# library's setjmp linked in:
# - glibc_o2 and glibc_o0 (gcc 13, glibc's libc.a, an own `_start`);
# - musl_o2 (the musl of zig cc; ZIG names zig).
# NAME.map lists the addresses of the functions (not kept; the tests hold them).
set -eu
cd "$(dirname "$0")"
for level in 2 0; do
    gcc-13 -O$level -DBARE -static -nostartfiles -fno-stack-protector \
        -Wl,--build-id=none,--gc-sections -o glibc_o$level twice.c
    nm glibc_o$level | grep -E ' (with_|keeps|_?_?_?(sig)?setjmp)' > glibc_o$level.map
    strip -s glibc_o$level
done
"${ZIG:-zig}" cc -target x86_64-linux-musl -static -O2 -o musl_o2 twice.c
nm musl_o2 | grep -E ' (with_|keeps|_?_?_?(sig)?setjmp)' > musl_o2.map
strip -s musl_o2
