#!/bin/sh
# stores.dll: stores.cpp (/O2) built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime. stores.so: the same by g++ -O1.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Brepro /TP stores.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:stores.dll stores.obj
g++ -O1 -fPIC -shared -nostdlib -fcf-protection=none -fno-stack-protector \
    -fno-asynchronous-unwind-tables -Wl,--build-id=none -s -o stores.so stores.cpp
