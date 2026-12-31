#!/bin/sh
# Build msvc_o2.dll from float_results.cpp and copied_numbers.dll from
# copied_numbers.cpp, table_calls.dll from table_calls.cpp,
# joined_results.dll from joined_results.cpp, int_results.dll from
# int_results.cpp, kept_results.dll from kept_results.cpp and kept_results.so
# from the same source with GCC 13, held_results.dll and held_results.so from
# held_results.cpp, one_call.dll from one_call.cpp, copied_callee.so from
# copied_callee.cpp with GCC, running_results.dll and running_results.so from
# running_results.cpp, stray_numbers.so from stray_numbers.cpp,
# second_results_o1.so to _o3.so from second_results.cpp,
# called_results_o0.so to _o2.so from called_results.cpp, stated_results.dll
# with its PDB and stated_results.so from stated_results.cpp, void_callees.dll
# and void_callees_od.dll with their PDBs from void_callees.cpp, cloned_results.so from
# cloned_results.cpp, with a stripped copy: MSVC cl.exe (x64, under Wine with msvc-wine, no other PDB),
# its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /MD /LD /GS- /GR- /Brepro float_results.cpp /Fe:msvc_o2.dll /link /Brepro
cl /nologo /O2 /MD /LD /GS- /GR- /Brepro copied_numbers.cpp /Fe:copied_numbers.dll /link /Brepro
cl /nologo /O2 /LD /GS- /GR- /Brepro table_calls.cpp /Fe:table_calls.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
cl /nologo /O2 /LD /GS- /GR- /Brepro joined_results.cpp /Fe:joined_results.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
cl /nologo /O1 /LD /GS- /GR- /Brepro int_results.cpp /Fe:int_results.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
cl /nologo /O1 /LD /GS- /GR- /Brepro kept_results.cpp /Fe:kept_results.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
cl /nologo /O2 /LD /GS- /GR- /Brepro held_results.cpp /Fe:held_results.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
cl /nologo /O2 /LD /GS- /GR- /Brepro one_call.cpp /Fe:one_call.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
g++-13 -O1 -g -fdebug-prefix-map="$PWD"=. -fPIC -shared -fvisibility=hidden \
    -o held_results.so held_results.cpp
g++-13 -O2 -g -fdebug-prefix-map="$PWD"=. -fPIC -shared -fvisibility=hidden \
    -o copied_callee.so copied_callee.cpp
g++-13 -O1 -fPIC -shared -s -o kept_results.so kept_results.cpp
g++-13 -O1 -g -fdebug-prefix-map="$PWD"=. -fPIC -shared \
    -o vector_results.so vector_results.cpp
rm -f one_call.obj one_call.lib one_call.exp held_results.obj held_results.lib held_results.exp kept_results.obj kept_results.lib kept_results.exp int_results.obj int_results.lib int_results.exp joined_results.obj joined_results.lib joined_results.exp table_calls.obj table_calls.lib table_calls.exp copied_numbers.obj copied_numbers.lib copied_numbers.exp float_results.obj msvc_o2.lib msvc_o2.exp
cl /nologo /O2 /LD /GS- /GR- /Brepro running_results.cpp /Fe:running_results.dll \
    /link /Brepro /NOENTRY /NODEFAULTLIB
g++-13 -O2 -fPIC -shared -s -o running_results.so running_results.cpp -lm
g++-13 -O2 -fPIC -shared -s -o stray_numbers.so stray_numbers.cpp
for o in 1 2 3; do
    g++-13 -O$o -fPIC -shared -s -o second_results_o$o.so second_results.cpp
done
for o in 0 1 2; do
    g++-13 -O$o -fPIC -shared -o called_results_o$o.so called_results.cpp
done
cl /nologo /O2 /Zi /LD /GS- /GR- /Brepro stated_results.cpp /Fe:stated_results.dll \
    /Fd:compiler.pdb /link /Brepro /NOENTRY /NODEFAULTLIB /OPT:REF \
    /PDB:stated_results.pdb /PDBALTPATH:stated_results.pdb
g++-13 -O2 -g -fdebug-prefix-map="$PWD"=. -fPIC -shared -fvisibility=hidden \
    -o stated_results.so stated_results.cpp
cl /nologo /O2 /Zi /LD /GS- /GR- /Brepro void_callees.cpp /Fe:void_callees.dll \
    /Fd:compiler.pdb /link /Brepro /NOENTRY /NODEFAULTLIB /OPT:REF \
    /PDB:void_callees.pdb /PDBALTPATH:void_callees.pdb
g++-13 -O2 -g -fdebug-prefix-map="$PWD"=. -fPIC -shared \
    -fno-semantic-interposition -Wl,-Bsymbolic \
    -fvisibility=hidden -o cloned_results.so cloned_results.cpp
objcopy --strip-all cloned_results.so cloned_results_stripped.so
cl /nologo /Od /Zi /LD /GS- /GR- /Brepro void_callees.cpp /Fe:void_callees_od.dll \
    /Fd:compiler.pdb /link /Brepro /NOENTRY /NODEFAULTLIB /OPT:REF \
    /PDB:void_callees_od.pdb /PDBALTPATH:void_callees_od.pdb
rm -f void_callees_od.lib void_callees_od.exp void_callees.obj void_callees.lib void_callees.exp
rm -f compiler.pdb stated_results.obj stated_results.lib stated_results.exp
rm -f running_results.obj running_results.lib running_results.exp one_call.obj one_call.lib one_call.exp held_results.obj held_results.lib held_results.exp kept_results.obj kept_results.lib kept_results.exp int_results.obj int_results.lib int_results.exp joined_results.obj joined_results.lib joined_results.exp table_calls.obj table_calls.lib table_calls.exp copied_numbers.obj copied_numbers.lib copied_numbers.exp float_results.obj msvc_o2.lib msvc_o2.exp
