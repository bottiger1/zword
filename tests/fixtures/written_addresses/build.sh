#!/bin/sh
# written_addresses_o1.so, _o2.so and _os.so: written_addresses.cpp built by
# g++ 13 with its DWARF; written_addresses.dll, .pdb: by MSVC 14.50 (cl.exe,
# x64) under Wine with msvc-wine, without the C runtime. MSVC needs its
# bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/written_addresses (the PDB records the path).
set -eu
cd "$(dirname "$0")"
for o in 1 2 s; do
    g++-13 -O$o -g -fdebug-prefix-map="$PWD"=. -fno-strict-aliasing -fPIC \
        -shared -o written_addresses_o$o.so written_addresses.cpp
done
cl /nologo /c /O1 /GS- /Z7 /Brepro /TP written_addresses.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:written_addresses.pdb \
    /PDBALTPATH:written_addresses.pdb /OUT:written_addresses.dll written_addresses.obj
rm -f written_addresses.obj written_addresses.lib written_addresses.exp
