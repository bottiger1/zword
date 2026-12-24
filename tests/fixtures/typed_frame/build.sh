#!/bin/sh
# frame_o{d,1,2}.dll and .pdb: frame.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; frame_o{0,2}.so: by g++ 13
# with its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from
# a copy of this directory at /tmp/zword-fixtures/typed_frame (the PDB records
# the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for level in 0 2; do
    g++-13 -O$level -g -fPIC -shared -nostdlib -fno-exceptions -fno-stack-protector \
        -o frame_o$level.so frame.cpp
done
for level in d 1 2; do
    name=frame_o$level
    cl /nologo /c /O$level /GS- /Z7 /Brepro /TP frame.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
        /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll frame.obj
    rm -f frame.obj $name.lib $name.exp
done
