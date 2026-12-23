#!/bin/sh
# quiet.so and quiet.dll: quiet.cpp, by the same compilers.
# dev.so: dev.cpp built by g++ 13; dev.dll: by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH
# and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -shared -nostdlib -Wl,--build-id=none -s -o dev.so dev.cpp
g++-13 -O1 -fPIC -shared -nostdlib -Wl,--build-id=none -s -o quiet.so quiet.cpp
cl /nologo /c /O2 /GS- /Brepro dev.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:dev.dll dev.obj
cl /nologo /c /O2 /GS- /Brepro quiet.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:quiet.dll quiet.obj
rm -f quiet.obj quiet.lib quiet.exp dev.obj dev.lib dev.exp
