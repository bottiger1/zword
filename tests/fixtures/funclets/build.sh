#!/bin/sh
# Build fh4.dll and fh3.dll from funclets.cpp: MSVC cl.exe (x64, under Wine
# with msvc-wine, no PDB), its bin/x64 on PATH and WINEPREFIX set. The two
# differ in the format of the exception tables.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /EHs /MD /LD /GS- /GR- /Brepro funclets.cpp /Fe:fh4.dll /link /Brepro
cl /nologo /O2 /EHs /d2FH4- /MD /LD /GS- /GR- /Brepro funclets.cpp /Fe:fh3.dll /link /Brepro
rm -f funclets.obj fh4.lib fh4.exp fh3.lib fh3.exp
