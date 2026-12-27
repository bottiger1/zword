#!/bin/sh
# named-o1, named-o2 (.dll and .pdb): lib.cpp (no debug information) and
# use.cpp, built by MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine,
# without the C runtime. MSVC needs its bin/x64 on PATH and WINEPREFIX set.
# Run in this directory: build.sh msvc.
set -eu
[ "$1" = msvc ] || exit 0
for level in 1 2; do
    # The linker adds to a PDB that is there.
    rm -f named-o$level.pdb
    cl /nologo /c /O$level /Gy /GS- /GR- /Brepro /TP lib.cpp
    cl /nologo /c /O$level /Gy /GS- /GR- /Z7 /Brepro /TP use.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
        /OPT:ICF /OPT:NOREF /Brepro /PDB:named-o$level.pdb /PDBALTPATH:named-o$level.pdb \
        /OUT:named-o$level.dll lib.obj use.obj
    rm -f lib.obj use.obj named-o$level.lib named-o$level.exp
done
