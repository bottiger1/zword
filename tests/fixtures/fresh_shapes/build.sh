#!/bin/sh
# shapes.so, cast.so, sentinel.so: built by g++ 14; shapes.dll, cast.dll and
# sentinel.dll: by MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine,
# shapes.dll without the C runtime. MSVC needs its bin/x64 on PATH and
# WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-14 -O2 -fPIC -fvisibility=hidden -fno-tree-vectorize -shared -nostdlib \
    -Wl,--build-id=none -o shapes.so shapes.cpp
g++-14 -O2 -fPIC -fvisibility=hidden -shared -s -Wl,--build-id=none -o cast.so cast.cpp
g++-14 -O2 -fPIC -fvisibility=hidden -fno-builtin -shared -Wl,--build-id=none \
    -o sentinel.so sentinel.cpp
cl /nologo /c /O2 /GS- /Brepro /Foshapes.obj shapes.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:shapes.dll shapes.obj
cl /nologo /O2 /EHs /GS- /MD /LD /Brepro cast.cpp /Fe:cast.dll /link /Brepro
cl /nologo /O2 /GS- /MD /LD /Oi- /Brepro sentinel.cpp /Fe:sentinel.dll /link /Brepro
rm -f shapes.obj shapes.lib shapes.exp cast.obj cast.lib cast.exp \
    sentinel.obj sentinel.lib sentinel.exp
