#!/bin/sh
# Build the fixtures of this directory from passed.cpp and stacked.cpp:
# - passed_gcc.so (g++ 13) with `./build.sh gcc`;
# - stacked_gcc.so and stacked.dll from stacked.cpp, the same way;
# - numbers_gcc.so (-O2), numbers_o0.so (-O0), numbers.dll (/O2) and
#   numbers_od.dll (/Od) from numbers.c, the same way;
# - behind_o1.dll (/O1) and behind_o2.dll (/O2) from behind.cpp, no runtime;
# - handed_o1.dll (/O1) and handed_o2.dll (/O2) from handed.cpp, with their PDBs;
# - behind_o1.so, behind_o2.so and behind_os.so from behind_gcc.cpp, with DWARF;
# - fifth_o1.dll (/O1) and fifth_o2.dll (/O2) from fifth.cpp, with their PDBs;
# - slots_o1.dll (/O1) and slots_o2.dll (/O2) from slots.cpp, with their PDBs;
# - bytes_o1.dll (/O1) and bytes_o2.dll (/O2) from bytes.cpp, with their PDBs;
# - received_o1.dll (/O1) and received_o2.dll (/O2) from received.cpp, with their PDBs;
# - format_o1.dll (/O1) and format_o2.dll (/O2) from format.cpp, with their PDBs;
# - chosen_o1.dll (/O1) from chosen.cpp, with its PDB;
# - passed.dll (/O2) and passed_o1.dll (/O1) (MSVC cl.exe, x64, under Wine
#   with msvc-wine, FH3 tables, no PDB) with `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
        -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o passed_gcc.so passed.cpp
    g++-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
        -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o stacked_gcc.so stacked.cpp
    for level in 1 2 s; do
        g++-13 -O$level -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib -fvisibility=hidden \
            -fno-exceptions -fno-stack-protector -fcf-protection=none \
            -Wl,--build-id=none -o behind_o$level.so behind_gcc.cpp
    done
    for level in 2:numbers_gcc 0:numbers_o0; do
        gcc-13 -O${level%%:*} -fwrapv -fPIC -shared -nostdlib -fvisibility=hidden \
            -fno-stack-protector -fcf-protection=none \
            -Wl,--build-id=none -o ${level##*:}.so numbers.c -lm
    done
    ;;
msvc)
    cl /nologo /O2 /EHs /MD /LD /GS- /GR- /d2FH4- /Brepro passed.cpp \
        /Fe:passed.dll /link /Brepro
    cl /nologo /O1 /EHs /MD /LD /GS- /GR- /d2FH4- /Brepro passed.cpp \
        /Fe:passed_o1.dll /link /Brepro
    cl /nologo /O2 /EHs /MD /LD /GS- /GR- /Brepro stacked.cpp \
        /Fe:stacked.dll /link /Brepro
    for level in 1 2; do
        cl /nologo /O$level /LD /GS- /GR- /Brepro behind.cpp /Fe:behind_o$level.dll \
            /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF
    done
    rm -f behind.obj behind_o*.lib behind_o*.exp
    for level in 1 2; do
        cl /nologo /O$level /Zi /LD /GS- /GR- /Brepro fifth.cpp /Fe:fifth_o$level.dll \
            /Fd:fifth_types.pdb /link /DEBUG /PDB:fifth_o$level.pdb \
            /PDBALTPATH:fifth_o$level.pdb /Brepro /NOENTRY /NODEFAULTLIB \
            /INCREMENTAL:NO /OPT:NOICF /OPT:REF
    done
    rm -f fifth.obj fifth_types.pdb fifth_o*.lib fifth_o*.exp
    for level in 1 2; do
        cl /nologo /O$level /Zi /LD /GS- /GR- /Brepro handed.cpp /Fe:handed_o$level.dll \
            /Fd:handed_types.pdb /link /DEBUG /PDB:handed_o$level.pdb \
            /PDBALTPATH:handed_o$level.pdb /Brepro /NOENTRY /NODEFAULTLIB \
            /INCREMENTAL:NO /OPT:NOICF /OPT:REF
    done
    rm -f handed.obj handed_types.pdb handed_o*.lib handed_o*.exp
    for level in 1 2; do
        cl /nologo /O$level /Zi /LD /GS- /GR- /Brepro slots.cpp /Fe:slots_o$level.dll \
            /Fd:slots_types.pdb /link /DEBUG /PDB:slots_o$level.pdb \
            /PDBALTPATH:slots_o$level.pdb /Brepro /NOENTRY /NODEFAULTLIB \
            /INCREMENTAL:NO /OPT:NOICF /OPT:REF
    done
    rm -f slots.obj slots_types.pdb slots_o*.lib slots_o*.exp
    for level in 1 2; do
        cl /nologo /O$level /Zi /LD /GS- /GR- /Brepro bytes.cpp /Fe:bytes_o$level.dll \
            /Fd:bytes_types.pdb /link /DEBUG /PDB:bytes_o$level.pdb \
            /PDBALTPATH:bytes_o$level.pdb /Brepro /NOENTRY /NODEFAULTLIB \
            /INCREMENTAL:NO /OPT:NOICF /OPT:REF
    done
    rm -f bytes.obj bytes_types.pdb bytes_o*.lib bytes_o*.exp
    for level in 1 2; do
        cl /nologo /O$level /Zi /LD /GS- /GR- /Brepro received.cpp /Fe:received_o$level.dll \
            /Fd:received_types.pdb /link /DEBUG /PDB:received_o$level.pdb \
            /PDBALTPATH:received_o$level.pdb /Brepro /NOENTRY /NODEFAULTLIB \
            /INCREMENTAL:NO /OPT:NOICF /OPT:REF
    done
    rm -f received.obj received_types.pdb received_o*.lib received_o*.exp
    for level in 1 2; do
        cl /nologo /O$level /Zi /LD /GS- /GR- /Brepro format.cpp /Fe:format_o$level.dll \
            /Fd:format_types.pdb /link /DEBUG /PDB:format_o$level.pdb \
            /PDBALTPATH:format_o$level.pdb /Brepro /NOENTRY /NODEFAULTLIB \
            /INCREMENTAL:NO /OPT:NOICF /OPT:REF
    done
    rm -f format.obj format_types.pdb format_o*.lib format_o*.exp
    cl /nologo /O1 /Zi /LD /GS- /GR- /Brepro chosen.cpp /Fe:chosen_o1.dll \
        /Fd:chosen_types.pdb /link /DEBUG /PDB:chosen_o1.pdb \
        /PDBALTPATH:chosen_o1.pdb /Brepro /NOENTRY /NODEFAULTLIB \
        /INCREMENTAL:NO /OPT:NOICF /OPT:REF
    rm -f chosen.obj chosen_types.pdb chosen_o1.lib chosen_o1.exp
    for level in 1 2; do
        cl /nologo /O$level /Gy /Zi /LD /GS- /GR- /Brepro surplus.cpp /Fe:surplus_o$level.dll \
            /Fd:surplus_types.pdb /link /DEBUG /PDB:surplus_o$level.pdb \
            /PDBALTPATH:surplus_o$level.pdb /Brepro /NOENTRY /NODEFAULTLIB \
            /INCREMENTAL:NO /OPT:ICF /OPT:REF
    done
    rm -f surplus.obj surplus_types.pdb surplus_o*.lib surplus_o*.exp
    for level in 1 2; do
        cl /nologo /O$level /Gy /Zi /LD /GS- /GR- /guard:cf /Brepro guarded.cpp \
            /Fe:guarded_o$level.dll /Fd:guarded_types.pdb /link /DEBUG \
            /PDB:guarded_o$level.pdb /PDBALTPATH:guarded_o$level.pdb /Brepro /NOENTRY \
            /NODEFAULTLIB /INCREMENTAL:NO /OPT:ICF /OPT:REF
    done
    rm -f guarded.obj guarded_types.pdb guarded_o*.lib guarded_o*.exp
    cl /nologo /O2 /MD /LD /GS- /Brepro numbers.c /Fe:numbers.dll /link /Brepro
    cl /nologo /Od /MD /LD /GS- /Brepro numbers.c /Fe:numbers_od.dll /link /Brepro
    rm -f numbers.obj numbers*.lib numbers*.exp
    rm -f stacked.obj stacked.lib stacked.exp
    rm -f passed.obj passed*.lib passed*.exp
    ;;
esac
