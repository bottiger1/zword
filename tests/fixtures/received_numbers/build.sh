#!/bin/sh
# Builds passed.dll and passed.pdb from passed.cpp: MSVC 14.50 (cl.exe 19.50,
# x64, under Wine with msvc-wine), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
rm -f passed.pdb
cl /nologo /O2 /GS- /GR- /LD /Zi /Brepro passed.cpp /Fe:passed.dll /link \
    /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /PDBALTPATH:passed.pdb
rm -f passed.obj passed.lib passed.exp vc140.pdb
