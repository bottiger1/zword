#!/bin/sh
# order_c1, order_c2, order_g1, order_g2: order.cpp at /O1, /O2, -O1 and -O2.
# halves.dll, halves.pdb: halves.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, with runtime.cpp in place of the C runtime; halves.so:
# by g++ 13 with its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set.
# Run from a copy of this directory at /root/zb/w/imp9/fx/typed_call_halves
# (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
rm -f halves.pdb
gcc="g++-13 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fno-builtin-sin -fno-builtin-cos -fno-builtin-sinf"
$gcc -c -o runtime.o runtime.cpp
$gcc -g -shared -nostdlib -o halves.so halves.cpp runtime.o
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP halves.cpp
cl /nologo /c /O2 /GS- /Brepro /TP runtime.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:halves.pdb /PDBALTPATH:halves.pdb /OUT:halves.dll halves.obj runtime.obj
for level in 1 2; do
    rm -f order_c$level.pdb
    g++-13 -O$level -fPIC -fvisibility=hidden -fno-exceptions -g -shared -nostdlib -o order_g$level.so order.cpp
    cl /nologo /c /O$level /GS- /GR- /Z7 /Brepro /TP order.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
        /OPT:NOICF /OPT:NOREF /Brepro /PDB:order_c$level.pdb /PDBALTPATH:order_c$level.pdb \
        /OUT:order_c$level.dll order.obj runtime.obj
done
rm -f *.obj *.o *.lib *.exp
