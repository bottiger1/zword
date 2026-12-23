#!/bin/sh
# moved.so: moved.cpp built by g++ 13; moved.dll: by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime. MSVC needs its bin/x64 on
# PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O1 -fPIC -shared -nostdlib -Wl,--build-id=none -falign-functions=16 -o moved.so moved.cpp
cl /nologo /c /O2 /GS- /Brepro moved.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:moved.dll moved.obj
rm -f moved.obj moved.lib moved.exp
