#!/bin/sh
# dev.so: dev.cpp built by g++ 13; dev.dll: by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH
# and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -shared -nostdlib -Wl,--build-id=none -s -o dev.so dev.cpp
cl /nologo /c /O2 /GS- /Brepro dev.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:dev.dll dev.obj
rm -f dev.obj dev.lib dev.exp
