#!/bin/sh
# Compile places.c into places.dll and fast.dll (x86-64 PE, needs cl and link
# of MSVC on the path; checked with 19.50) and places.so and fast.so (x86-64
# ELF, needs gcc-13).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
cp "$here/places.c" "$work/"
cd "$work"
for build in "places /fp:precise" "fast /fp:fast"; do
    set -- $build
    cl /nologo /c /O2 /GS- /Gy "$2" /Fo"$1.obj" places.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
        "/OUT:$1.dll" "$1.obj"
    cp "$1.dll" "$out/"
done
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/places.so" places.c
gcc-13 -O2 -ffast-math -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/fast.so" places.c
