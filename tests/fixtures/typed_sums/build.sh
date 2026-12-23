#!/bin/sh
# sums.dll, sums.pdb: sums.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; sums.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_sums (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o sums.so sums.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP sums.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:sums.pdb /PDBALTPATH:sums.pdb /OUT:sums.dll sums.obj
rm -f sums.obj sums.lib sums.exp
