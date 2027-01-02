#!/bin/sh
# object.dll: object.cpp built by MSVC 14.50 (cl.exe /O2, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and
# WINEPREFIX set. object.so: built by g++ 14 for x86-64.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /GR- /Brepro /TP object.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:object.dll object.obj
rm -f object.obj object.lib object.exp
g++-14 -O2 -fno-rtti -fno-plt -fPIC -fvisibility=protected -shared -nostdlib \
    -Wl,--build-id=none -s -o object.so object.cpp
