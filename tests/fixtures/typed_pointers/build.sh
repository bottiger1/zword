#!/bin/sh
# pointers.dll, pointers.pdb: pointers.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; pointers.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_pointers (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -fno-rtti \
    -o pointers.so pointers.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP pointers.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:pointers.pdb /PDBALTPATH:pointers.pdb /OUT:pointers.dll pointers.obj
rm -f pointers.obj pointers.lib pointers.exp
