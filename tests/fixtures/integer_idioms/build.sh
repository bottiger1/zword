#!/bin/sh
# Compile ints.c into ints.so (GCC, x86-64 ELF) and ints.dll (MSVC, x86-64
# PE). Needs gcc and, on the path, cl and link (checked with GCC 13.3 and
# Visual C++ 19.44; the committed files are theirs).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$here"
gcc -O2 -fvisibility=hidden -fcf-protection=none -shared -fPIC -nostdlib -s \
    -Wl,--build-id=none -o "$out/ints.so" ints.c
work=$(mktemp -d)
cp ints.c "$work"
(
    cd "$work"
    cl /nologo /c /O2 /GS- ints.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /BREPRO /OUT:ints.dll ints.obj
)
cp "$work/ints.dll" "$out/ints.dll"
