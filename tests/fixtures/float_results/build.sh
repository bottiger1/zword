#!/bin/sh
# Build msvc_o2.dll from float_results.cpp and copied_numbers.dll from
# copied_numbers.cpp, and table_calls.dll from table_calls.cpp: MSVC cl.exe (x64, under Wine with msvc-wine, no PDB),
# its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /MD /LD /GS- /GR- /Brepro float_results.cpp /Fe:msvc_o2.dll /link /Brepro
cl /nologo /O2 /MD /LD /GS- /GR- /Brepro copied_numbers.cpp /Fe:copied_numbers.dll /link /Brepro
cl /nologo /O2 /LD /GS- /GR- /Brepro table_calls.cpp /Fe:table_calls.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
rm -f table_calls.obj table_calls.lib table_calls.exp copied_numbers.obj copied_numbers.lib copied_numbers.exp float_results.obj msvc_o2.lib msvc_o2.exp
