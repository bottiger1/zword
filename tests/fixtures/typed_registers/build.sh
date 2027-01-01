#!/bin/sh
# registers.dll and turns.dll with their PDBs: the source of each built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and WINEPREFIX
# set. Run from a copy of this directory at /tmp/zword-fixtures/typed_registers (the
# PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for name in registers turns; do
    cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP $name.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
        /OPT:NOICF /OPT:NOREF /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll $name.obj
done
