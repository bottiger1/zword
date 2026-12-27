#!/bin/sh
# unions.dll, unions.pdb: unions.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; unions.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_unions (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -o unions.so unions.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP unions.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:unions.pdb /PDBALTPATH:unions.pdb /OUT:unions.dll unions.obj
rm -f unions.obj unions.lib unions.exp
