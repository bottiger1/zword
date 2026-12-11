#!/bin/sh
# Builds vptrs.so (x86-64 ELF: g++ 13.3, -O2 -fPIC, hidden visibility,
# stripped), vptrs-symbols.so (the same build with its symbols),
# vptrs-nortti.so (stripped, with -fno-rtti) and vptrs.dll
# (x86-64 PE: MSVC cl 14.50 under Wine, /O2 /GR) from vptrs.cpp.
# Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
CL_EXE="${CL_EXE:-cl}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for rtti in rtti nortti; do
    name=vptrs
    flag=
    if [ "$rtti" = nortti ]; then
        name=vptrs-nortti
        flag=-fno-rtti
    fi
    (cd "$here" && g++ -O2 -fPIC -shared -fvisibility=hidden -s -fno-exceptions $flag \
        -fno-devirtualize-speculatively -Wl,-soname,$name.so -o "$out/$name.so" vptrs.cpp)
done
(cd "$here" && g++ -O2 -fPIC -shared -fvisibility=hidden -fno-exceptions \
    -fno-devirtualize-speculatively -Wl,-soname,vptrs.so -o "$out/vptrs-symbols.so" vptrs.cpp)
cd "$tmp"
cp "$here/vptrs.cpp" .
WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /GR /MD /LD vptrs.cpp
cp vptrs.dll "$out/"
