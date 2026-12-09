#!/bin/sh
# Compile musl.c into a static, stripped x86-64 ELF against musl (musl.elf).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-musl -O2 -fno-builtin -static -s -o "$out/musl.elf" "$here/musl.c"
