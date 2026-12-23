#!/bin/sh
# Builds ends.so, slots.so, slots-stripped.so, slots-nortti.so and arrays.so
# (x86-64 ELF: g++ 13, gold), and arrays.dll and names.dll (x86-64 PE: MSVC
# cl under Wine, CL_EXE).
# Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$here"
gcc() {
    name=$1
    shift
    "${CXX:-g++-13}" -O2 -fPIC -shared -fvisibility=hidden -ffunction-sections -fdata-sections \
        -fno-exceptions -fuse-ld=gold -Wl,-x -Wl,-soname,"$name" -o "$out/$name" "$@"
}
# Local symbols left out.
gcc ends.so ends.cpp
gcc slots.so slots.cpp
gcc slots-stripped.so -s slots.cpp
gcc slots-nortti.so -fno-rtti slots.cpp
gcc arrays.so -fno-rtti -s arrays.cpp
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp arrays.cpp names.cpp "$tmp/"
cd "$tmp"
WINEDEBUG=-all "${CL_EXE:-cl}" /nologo /Od /GS- /GR- /MD /LD arrays.cpp >&2
WINEDEBUG=-all "${CL_EXE:-cl}" /nologo /O2 /GS- /GR /MD /LD names.cpp >&2
cp arrays.dll names.dll "$out/"
