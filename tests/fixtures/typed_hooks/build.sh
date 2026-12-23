#!/bin/sh
# hooks.dll, hooks.pdb: hooks.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; hooks.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_hooks (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
    -fno-devirtualize-speculatively -o hooks.so hooks.cpp
cl /nologo /c /O2 /GR- /GS- /Z7 /Brepro /TP hooks.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:hooks.pdb /PDBALTPATH:hooks.pdb /OUT:hooks.dll hooks.obj
rm -f hooks.obj hooks.lib hooks.exp
