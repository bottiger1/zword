#!/bin/sh
# Builds truth.dll and truth.pdb from truth.cpp: MSVC 14.50 (cl.exe 19.50, x64,
# under Wine with msvc-wine), its bin/x64 on PATH and WINEPREFIX set; truth.so
# with g++ 13 and its DWARF.
set -eu
cd "$(dirname "$0")"
rm -f truth.pdb
cl /nologo /O2 /GS- /GR- /LD /Zi /Brepro truth.cpp /Fe:truth.dll /link \
    /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /OPT:NOICF \
    /PDBALTPATH:truth.pdb
g++-13 -O2 -g -fPIC -fvisibility=hidden -fno-rtti -shared -nostdlib \
    -Wl,--build-id=none -o truth.so truth.cpp
rm -f truth.obj truth.lib truth.exp vc140.pdb
