#!/bin/sh
# build.sh gcc: kept.so, cold.so and handed.so by GCC 13 for x86-64 System V,
# symbols kept, handed.so with debug information; own.so stripped.
# scratch-o2.so, scratch-o3.so, guessed-o2.so, guessed-o3.so, marks-o2.so and marks-o3.so with debug information too.
# build.sh msvc: handed.dll, scratch.dll, same.dll and ignored.dll (/GL, /LTCG) with their PDBs by MSVC (cl.exe, x64) under Wine.
# Run in this directory.
set -eu
O='-O2 -fPIC -shared -nostdlib -fcf-protection=none -Wl,--build-id=none -Wl,-Bsymbolic'
case "$1" in
gcc)
    gcc-13 $O -o kept.so kept.c
    gcc-13 $O -fno-strict-aliasing -o cold.so cold.c
    g++-13 $O -fno-align-functions -s -o own.so own.cpp
    gcc-13 -g -fno-semantic-interposition $O -o handed.so handed.c
    gcc-13 -g -fno-semantic-interposition $O -o scratch-o2.so scratch.c
    gcc-13 -g -fno-semantic-interposition $O -O3 -o scratch-o3.so scratch.c
    gcc-13 -g -fno-semantic-interposition $O -o guessed-o2.so guessed.c
    gcc-13 -g -fno-semantic-interposition $O -O3 -o guessed-o3.so guessed.c
    gcc-13 -g -fno-semantic-interposition $O -o marks-o2.so marks.c
    gcc-13 -g -fno-semantic-interposition $O -O3 -o marks-o3.so marks.c
    ;;
msvc)
    for name in handed scratch same; do
        cl /nologo /c /O2 /GS- /Z7 /Brepro $name.c
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:NOREF /OPT:NOICF /INCREMENTAL:NO /Brepro \
            /DEBUG:FULL /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll $name.obj
        rm -f $name.obj
    done
    cl /nologo /c /O2 /GL /GR- /GS- /Z7 /Brepro ignored.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /LTCG /OPT:REF /OPT:NOICF /INCREMENTAL:NO /Brepro \
        /DEBUG:FULL /PDB:ignored.pdb /PDBALTPATH:ignored.pdb /OUT:ignored.dll ignored.obj
    rm -f ignored.obj ignored.lib ignored.exp
    ;;
esac
