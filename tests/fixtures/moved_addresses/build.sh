#!/bin/sh
# pointer.so and pointer.dll are not optimized (-O0, /Od); chosen.so and
# chosen.dll are (-O3, /O2).
# moved.so: moved.cpp built by g++ 13; moved.dll: by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime. MSVC needs its bin/x64 on
# PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O1 -fPIC -shared -nostdlib -Wl,--build-id=none -falign-functions=16 -o moved.so moved.cpp
g++-13 -O0 -fPIC -shared -nostdlib -Wl,--build-id=none -o pointer.so pointer.cpp
g++-13 -O3 -fPIC -shared -nostdlib -Wl,--build-id=none -s -o chosen.so chosen.cpp
cl /nologo /c /O2 /GS- /Brepro moved.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:moved.dll moved.obj
cl /nologo /c /O2 /GS- /Brepro chosen.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:chosen.dll chosen.obj
cl /nologo /c /Od /GS- /Brepro pointer.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:pointer.dll pointer.obj
rm -f chosen.obj chosen.lib chosen.exp pointer.obj pointer.lib pointer.exp moved.obj moved.lib moved.exp
