#!/bin/sh
# Builds shape.dll from shape.cpp: MSVC 14.50 (cl.exe 19.50, x64, under Wine
# with msvc-wine), with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
[ "${1:-msvc}" = msvc ] || exit 0
cl /nologo /O2 /GS- /GR- /LD /Brepro shape.cpp /Fe:shape.dll /link /Brepro \
    /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /ALIGN:8192
rm -f shape.obj shape.lib shape.exp
