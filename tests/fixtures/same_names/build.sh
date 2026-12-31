#!/bin/sh
# Two files in C with a `struct S` of their own each, with cl 19 (x64): 12 and
# 8 bytes in f1.c and f2.c, 16 and 12 bytes in h1.c and h2.c.
set -e
make() {
    cl /nologo /c "$2" /GS- /Zi "$3" "$4" "/Fd$1vc.pdb"
    link /nologo /DLL /DEBUG /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF \
        "/OUT:$1.dll" "/PDB:$1.pdb" "/PDBALTPATH:$1.pdb" "${3%.c}.obj" "${4%.c}.obj"
}
make f_o2 /O2 f1.c f2.c
make f_od /Od f1.c f2.c
make h_od /Od h1.c h2.c
