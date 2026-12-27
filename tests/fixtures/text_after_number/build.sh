#!/bin/sh
# Builds text.dll from text.cpp: MSVC 14.50 (cl.exe 19.50, x64, under Wine
# with msvc-wine), with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
[ "${1:-msvc}" = msvc ] || exit 0
cl /nologo /O2 /GS- /GR- /LD /Brepro text.cpp /Fe:text.dll /link /Brepro \
    /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF
rm -f text.obj text.lib text.exp
