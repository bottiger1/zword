#!/bin/sh
# folded.dll and pure.dll from their sources, by MSVC 14.50 (cl.exe
# 19.50.35741, x64) under Wine with msvc-wine, with the C runtime as a DLL.
# The linker folds the two functions `area` of folded.dll. The addresses in
# the tests are those of the map files. Run with MSVC's bin/x64 on PATH and
# WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
for name in folded pure; do
    cl /nologo /LD /O2 /GS- /MD $name.cpp /Fe$name.dll /link /MAP:$name.map /Brepro /INCREMENTAL:NO
    grep -E 'area@|sides@|measure|_purecall' $name.map | grep -v unwind
    rm -f $name.obj $name.lib $name.exp $name.map
done
