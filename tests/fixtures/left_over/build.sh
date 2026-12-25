#!/bin/sh
# Build exits.dll from exits.cpp: MSVC cl.exe (x64, under Wine with msvc-wine,
# no PDB), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /LD /GS- /GR- /Brepro exits.cpp /Fe:exits.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
rm -f exits.obj exits.lib exits.exp
