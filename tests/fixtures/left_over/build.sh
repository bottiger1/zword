#!/bin/sh
# Builds exits.dll from exits.cpp: MSVC 14.50 (cl.exe 19.50, x64, under Wine
# with msvc-wine, no PDB), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /LD /GS- /GR- /Brepro exits.cpp /Fe:exits.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF
rm -f exits.obj exits.lib exits.exp
