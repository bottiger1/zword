#!/bin/sh
# Two files in C with a `struct S` of their own each, with cl 19 (x64): 12 and
# 8 bytes in f1.c and f2.c, 16 and 12 bytes in h1.c and h2.c, and in p1.c and
# p2.c, q1.cpp and q2.cpp, which are linked in both orders.
set -e
make() {
    cl /nologo /c "$2" /GS- /Zi "$3" "$4" "/Fd$1vc.pdb"
    link /nologo /DLL /DEBUG /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF \
        "/OUT:$1.dll" "/PDB:$1.pdb" "/PDBALTPATH:$1.pdb" "${3%.*}.obj" "${4%.*}.obj"
}
make f_o2 /O2 f1.c f2.c
make f_od /Od f1.c f2.c
make h_od /Od h1.c h2.c
make p_o2 /O2 p1.c p2.c
make p_od /Od p1.c p2.c
make pr_o2 /O2 p2.c p1.c
make pr_od /Od p2.c p1.c
make q_o2 /O2 q1.cpp q2.cpp
make qr_od /Od q2.cpp q1.cpp
for first in /DFIRST /DSECOND; do
    cl /nologo /c /O2 /GS- /Z7 "$first" again.c
    link /nologo /DLL /DEBUG /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /OPT:NOICF \
        /OUT:again.dll /PDB:again.pdb /PDBALTPATH:again.pdb again.obj
done
