#!/bin/sh
# stores.dll: stores.cpp (/O2) built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime. stores.so: the same by g++ -O1.
# handler.so: handler.cpp by g++ -O2, which has exceptions. unindexed.so: the same
# without .eh_frame_hdr, as g++ -static links.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Brepro /TP stores.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:stores.dll stores.obj
g++ -O1 -fPIC -shared -nostdlib -fcf-protection=none -fno-stack-protector \
    -fno-asynchronous-unwind-tables -Wl,--build-id=none -s -o stores.so stores.cpp
g++ -O2 -fPIC -shared -fcf-protection=none -fno-stack-protector \
    -Wl,--build-id=none -s -o handler.so handler.cpp
g++ -O2 -fPIC -shared -fcf-protection=none -fno-stack-protector \
    -Wl,--build-id=none -Wl,--no-eh-frame-hdr -s -o unindexed.so handler.cpp
