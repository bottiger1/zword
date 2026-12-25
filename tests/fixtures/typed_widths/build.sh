#!/bin/sh
# widths.dll, widths.pdb: widths.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; widths.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_widths (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o widths.so widths.cpp
cl /nologo /c /O1 /GS- /Z7 /Brepro /TP widths.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:widths.pdb /PDBALTPATH:widths.pdb /OUT:widths.dll widths.obj
rm -f widths.obj widths.lib widths.exp
