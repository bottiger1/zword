#!/bin/sh
# frames.dll: frames.c (/O2) built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, with only __chkstk of the C runtime. MSVC needs its bin/x64 on
# PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Brepro /TC frames.c
link /nologo /DLL /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:frames.dll frames.obj libcmt.lib
rm -f frames.obj frames.lib frames.exp
