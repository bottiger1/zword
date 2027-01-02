#!/bin/sh
# Builds handed.dll and tables.dll (MSVC 14.50, cl.exe 19.50, x64, under Wine with msvc-wine, its bin/x64 on PATH and
# WINEPREFIX set) and handed.so (g++ 14) from handed.cpp, without debug information.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /LD /GS- /GR- /Brepro handed.cpp /Fe:handed.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF
rm -f handed.obj handed.lib handed.exp
g++-14 -O2 -fPIC -fno-exceptions -shared -nostdlib -s -Wl,-Bsymbolic -o handed.so handed.cpp
cl /nologo /O2 /MD /LD /GS- /GR- /volatileMetadata- /Brepro tables.cpp ucrt.lib /Fe:tables.dll \
    /link /Brepro /NOENTRY /INCREMENTAL:NO /OPT:NOICF
rm -f tables.obj tables.lib tables.exp
