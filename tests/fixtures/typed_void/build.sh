#!/bin/sh
# void.dll, void.pdb: void.cpp built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime. MSVC needs its bin/x64 on
# PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/typed_void (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /Gy /GS- /GR- /Z7 /Brepro /TP void.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:ICF /OPT:NOREF /Brepro /PDB:void.pdb /PDBALTPATH:void.pdb \
    /OUT:void.dll void.obj
rm -f void.obj void.lib void.exp
