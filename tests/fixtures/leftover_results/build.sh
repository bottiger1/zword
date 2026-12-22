#!/bin/sh
# Compile results.c into results.dll (MSVC, x86-64 PE). Needs cl and link on
# the path (the committed file is of Visual C++ 19.44).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
cp "$here/results.c" "$work"
(
    cd "$work"
    cl /nologo /c /O2 /GS- results.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /BREPRO /OUT:results.dll results.obj
)
cp "$work/results.dll" "$out/results.dll"
