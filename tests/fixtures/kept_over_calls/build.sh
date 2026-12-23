#!/bin/sh
# build.sh gcc: kept.so and handed.so by GCC 13 for x86-64 System V, symbols
# kept, handed.so with debug information.
# build.sh msvc: handed.dll and handed.pdb by MSVC (cl.exe, x64) under Wine.
# Run in this directory.
set -eu
O='-O2 -fPIC -shared -nostdlib -fcf-protection=none -Wl,--build-id=none -Wl,-Bsymbolic'
case "$1" in
gcc)
    gcc-13 $O -o kept.so kept.c
    gcc-13 -g -fno-semantic-interposition $O -o handed.so handed.c
    ;;
msvc)
    cl /nologo /c /O2 /GS- /Z7 /Brepro handed.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:NOREF /OPT:NOICF /INCREMENTAL:NO /Brepro \
        /DEBUG:FULL /PDB:handed.pdb /PDBALTPATH:handed.pdb /OUT:handed.dll handed.obj
    rm -f handed.obj
    ;;
esac
