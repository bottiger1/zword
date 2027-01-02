#!/bin/sh
# tail.dll: tail.c (/O2) built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and
# WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Brepro /TC tail.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:tail.dll tail.obj
rm -f tail.obj tail.lib tail.exp
