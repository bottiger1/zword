#!/bin/sh
# past.dll, past.pdb: past.cpp built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime, identical functions folded. MSVC needs
# its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/typed_past (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /Gy /GS- /GR- /Z7 /Brepro /TP past.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:ICF /OPT:NOREF /Brepro /PDB:past.pdb /PDBALTPATH:past.pdb \
    /OUT:past.dll past.obj
rm -f past.obj past.lib past.exp
