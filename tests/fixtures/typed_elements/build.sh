#!/bin/sh
# elements.dll, elements.pdb: elements.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; elements.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_elements (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o elements.so elements.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP elements.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:elements.pdb /PDBALTPATH:elements.pdb /OUT:elements.dll elements.obj
rm -f elements.obj elements.lib elements.exp
