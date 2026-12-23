#!/bin/sh
# beside.so: beside.cpp built by g++ 13; beside.dll: by MSVC 14.50 (cl.exe,
# x64) under Wine with msvc-wine, without the C runtime. MSVC needs its
# bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -shared -nostdlib -Wl,--build-id=none \
    -Wl,--section-start=.levels=0xe000 -Wl,--section-start=.cells=0xf000 \
    -o beside.so beside.cpp
cl /nologo /c /O2 /GS- /Brepro beside.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /BASE:0x10000 /HIGHENTROPYVA:NO /DYNAMICBASE /OUT:beside.dll beside.obj
rm -f beside.obj beside.lib beside.exp
