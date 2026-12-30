#!/bin/sh
# strings_o1.dll, strings_o2.dll and their PDBs: strings.cpp with debug
# information and plain.cpp without it; ends_o1.dll and ends_o2.dll: ends.cpp;
# at /O1 and at /O2, built by MSVC 14.50
# (cl.exe, x64) under Wine with msvc-wine, without the C runtime.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/short_strings (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for level in 1 2; do
    cl /nologo /c /O$level /GS- /Z7 /Brepro /TP strings.cpp
    cl /nologo /c /O$level /GS- /Brepro /TP plain.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
        /Brepro /PDB:strings_o$level.pdb /PDBALTPATH:strings_o$level.pdb \
        /OUT:strings_o$level.dll strings.obj plain.obj
    cl /nologo /c /O$level /GS- /Z7 /Brepro /TP ends.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
        /Brepro /PDB:ends_o$level.pdb /PDBALTPATH:ends_o$level.pdb /OUT:ends_o$level.dll ends.obj
    rm -f strings.obj plain.obj ends.obj *_o$level.lib *_o$level.exp
done
