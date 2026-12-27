#!/bin/sh
# number_results.dll, number_results.pdb: number_results.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; number_results.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_number_results (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o number_results.so number_results.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP number_results.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:number_results.pdb /PDBALTPATH:number_results.pdb /OUT:number_results.dll number_results.obj
rm -f number_results.obj number_results.lib number_results.exp
