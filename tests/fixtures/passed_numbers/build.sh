#!/bin/sh
# Builds numbers.dll and numbers.so from numbers.cpp, cookie.dll from
# cookie.cpp, halves.dll, halves.pdb and halves.so from halves.cpp, and
# pairs.dll from pairs.cpp: MSVC cl.exe (x64, under Wine with msvc-wine, a PDB
# for halves.dll alone), its bin/x64 on PATH and WINEPREFIX set, and GCC 13.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /LD /GS- /GR- /Brepro numbers.cpp /Fe:numbers.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB /OPT:NOICF
cl /nologo /O2 /LD /GS /GR- /Brepro cookie.cpp /Fe:cookie.dll \
    /link /Brepro /OPT:REF libcmt.lib libucrt.lib libvcruntime.lib kernel32.lib
cl /nologo /O2 /LD /GS- /GR- /Zi /Brepro halves.cpp /Fe:halves.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB /OPT:NOICF /OPT:REF /INCREMENTAL:NO \
    /DEBUG:FULL /PDB:halves.pdb /PDBALTPATH:halves.pdb
cl /nologo /O2 /LD /GS- /GR- /Brepro pairs.cpp /Fe:pairs.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB /OPT:NOICF
g++-13 -O2 -g -fPIC -shared -fno-semantic-interposition -Wl,-Bsymbolic \
    -o halves.so halves.cpp
g++-13 -O2 -fPIC -shared -fno-semantic-interposition -Wl,-Bsymbolic \
    -o numbers.so numbers.cpp
rm -f numbers.obj numbers.lib numbers.exp cookie.obj cookie.lib cookie.exp \
    pairs.obj pairs.lib pairs.exp \
    halves.obj halves.lib halves.exp vc140.pdb
