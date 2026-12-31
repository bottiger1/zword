#!/bin/sh
# parts.dll: parts.c (/O2) built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. parts.so: the same by gcc -O2.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Brepro /TC parts.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:parts.dll parts.obj
gcc-14 -O2 -fPIC -shared -nostdlib -fcf-protection=none -fno-stack-protector \
    -Wl,--build-id=none -s -o parts.so parts.c
rm -f parts.obj parts.lib parts.exp
