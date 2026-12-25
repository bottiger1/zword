#!/bin/sh
# Build msvc_o2.dll from float_results.cpp and copied_numbers.dll from
# copied_numbers.cpp: MSVC cl.exe (x64, under Wine with msvc-wine, no PDB),
# its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /MD /LD /GS- /GR- /Brepro float_results.cpp /Fe:msvc_o2.dll /link /Brepro
cl /nologo /O2 /MD /LD /GS- /GR- /Brepro copied_numbers.cpp /Fe:copied_numbers.dll /link /Brepro
rm -f copied_numbers.obj copied_numbers.lib copied_numbers.exp float_results.obj msvc_o2.lib msvc_o2.exp
