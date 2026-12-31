#!/bin/sh
# one.dll with its PDB: one.cpp built by MSVC 14.50 (cl.exe, x64, /O2) under
# Wine with msvc-wine, without the C runtime, linked with /OPT:ICF. one.so: by
# g++ 13 -O2 with its DWARF and symbols, linked by gold with --icf=all.
# alias.so: alias.cpp by g++ 13 -O2, two of whose functions are aliases of two
# others, without debug information. names.dll and names.so: names.c, built as
# one.cpp. MSVC needs
# its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/one_of (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
flags="-O2 -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -fcf-protection=none"
g++-13 $flags -g -ffunction-sections -fno-ipa-icf -fuse-ld=gold -Wl,--icf=all -o one.so one.cpp
gcc-13 $flags -g -ffunction-sections -fno-ipa-icf -fuse-ld=gold -Wl,--icf=all -o names.so names.c
g++-13 $flags -o alias.so alias.cpp
for source in '/TP one.cpp' '/TC names.c'; do
    name=${source#* }
    name=${name%.*}
    cl /nologo /c /O2 /GS- /Gy /Z7 /Brepro $source
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
        /OPT:ICF /OPT:NOREF /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll $name.obj
    rm -f $name.obj $name.lib $name.exp
done
