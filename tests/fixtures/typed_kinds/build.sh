#!/bin/sh
# kinds.dll, kinds.pdb: kinds.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; kinds.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_kinds (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -fwrapv -o kinds.so kinds.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP kinds.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:kinds.pdb /PDBALTPATH:kinds.pdb /OUT:kinds.dll kinds.obj
rm -f kinds.obj kinds.lib kinds.exp
