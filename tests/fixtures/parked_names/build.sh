#!/bin/sh
# Build the images of this directory from names.c:
# - gcc_o0.so and gcc_o2.so (gcc 13, with DWARF) with `./build.sh gcc`;
# - msvc_od.dll and msvc_o2.dll with their PDBs (MSVC cl.exe, x64, under Wine
#   with msvc-wine) with `./build.sh msvc`, MSVC's bin/x64 on PATH and
#   WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for level in 0 2; do
        gcc-13 -g -O$level -fPIC -shared -nostdlib -ffp-contract=off \
            -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
            -o gcc_o$level.so names.c
    done
    ;;
msvc)
    for level in d 2; do
        cl /nologo /Z7 /O$level /GS- /Brepro /c names.c /Fo:names.obj
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG /INCREMENTAL:NO /OPT:REF \
            /OPT:NOICF /Brepro /PDBALTPATH:msvc_o$level.pdb /PDB:msvc_o$level.pdb \
            /OUT:msvc_o$level.dll names.obj
        rm -f names.obj msvc_o$level.lib msvc_o$level.exp
    done
    ;;
esac
