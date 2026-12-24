#!/bin/sh
# loads.dll, loads.pdb: loads.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; loads.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_loads (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o loads.so loads.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP loads.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:loads.pdb /PDBALTPATH:loads.pdb /OUT:loads.dll loads.obj
rm -f loads.obj loads.lib loads.exp
