#!/bin/sh
# Builds last.dll from last.cpp: MSVC 14.50 (cl.exe 19.50, x64, under Wine
# with msvc-wine, no PDB), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /LD /GS- /GR- /Brepro last.cpp /Fe:last.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF
rm -f last.obj last.lib last.exp
