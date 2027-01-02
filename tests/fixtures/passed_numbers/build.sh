#!/bin/sh
# Builds numbers.dll and numbers.so from numbers.cpp and cookie.dll from
# cookie.cpp: MSVC cl.exe (x64, under Wine with msvc-wine, no PDB), its bin/x64
# on PATH and WINEPREFIX set, and GCC 13.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /LD /GS- /GR- /Brepro numbers.cpp /Fe:numbers.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB /OPT:NOICF
cl /nologo /O2 /LD /GS /GR- /Brepro cookie.cpp /Fe:cookie.dll \
    /link /Brepro /OPT:REF libcmt.lib libucrt.lib libvcruntime.lib kernel32.lib
g++-13 -O2 -fPIC -shared -fno-semantic-interposition -Wl,-Bsymbolic \
    -o numbers.so numbers.cpp
rm -f numbers.obj numbers.lib numbers.exp cookie.obj cookie.lib cookie.exp
