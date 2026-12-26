#!/bin/sh
# caught.dll, caught.pdb: caught.cpp built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a
# copy of this directory at /tmp/zword-fixtures/typed_caught (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /EHs /MD /GS- /Z7 /Brepro /TP caught.cpp
link /nologo /DLL /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF /Brepro \
    /PDB:caught.pdb /PDBALTPATH:caught.pdb /OUT:caught.dll caught.obj
