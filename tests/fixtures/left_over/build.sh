#!/bin/sh
# Builds exits.dll and calls.dll from the sources beside it: MSVC 14.50 (cl.exe 19.50, x64, under Wine
# with msvc-wine, no PDB), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
for name in exits calls; do
    cl /nologo /O2 /LD /GS- /GR- /Brepro $name.cpp /Fe:$name.dll \
        /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF
    rm -f $name.obj $name.lib $name.exp
done
