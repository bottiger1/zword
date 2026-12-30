#!/bin/sh
# local_types.dll, local_types.pdb: local_types.cpp built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and WINEPREFIX
# set. Run from a copy of this directory at /tmp/zword-fixtures/local_types (the
# PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP local_types.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:local_types.pdb /PDBALTPATH:local_types.pdb \
    /OUT:local_types.dll local_types.obj
