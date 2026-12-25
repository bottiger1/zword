#!/bin/sh
# made.dll, made.pdb: made.cpp built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime; made.so: by g++ 13 with its DWARF.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/typed_made (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -fvisibility=hidden -g -shared -nostdlib -o made.so made.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP made.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    '/ALTERNATENAME:??_7type_info@@6B@=?seen@@3HC' /OPT:NOICF /OPT:NOREF /Brepro /PDB:made.pdb /PDBALTPATH:made.pdb /OUT:made.dll made.obj
rm -f made.obj made.lib made.exp
