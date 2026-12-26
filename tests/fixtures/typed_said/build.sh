#!/bin/sh
# said.dll, said.pdb: said.cpp built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and WINEPREFIX
# set. Run from a copy of this directory at /tmp/zword-fixtures/typed_said (the
# PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP said.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:said.pdb /PDBALTPATH:said.pdb /OUT:said.dll said.obj
