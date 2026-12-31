#!/bin/sh
# Builds checked.dll from checked.cpp beside it: MSVC 14.50 (cl.exe 19.50, x64, under Wine with msvc-wine,
# no PDB, the default /GS), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /LD /GR- /Brepro checked.cpp /Fe:checked.dll \
    /link /Brepro /INCREMENTAL:NO /OPT:REF /OPT:NOICF \
    libcmt.lib libucrt.lib libvcruntime.lib kernel32.lib
rm -f checked.obj checked.lib checked.exp
