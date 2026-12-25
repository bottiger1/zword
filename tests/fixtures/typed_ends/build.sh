#!/bin/sh
# ends.dll, ends.pdb: ends.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; ends.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_ends (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -fno-rtti \
    -o ends.so ends.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP ends.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:ends.pdb /PDBALTPATH:ends.pdb /OUT:ends.dll ends.obj
rm -f ends.obj ends.lib ends.exp
