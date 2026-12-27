#!/bin/sh
# held.dll, held.pdb: held.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; held.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_held (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -o held.so held.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP held.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:held.pdb /PDBALTPATH:held.pdb /OUT:held.dll held.obj
rm -f held.obj held.lib held.exp
