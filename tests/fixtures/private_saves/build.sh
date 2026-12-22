#!/bin/sh
# Build the fixtures of this directory from private.cpp:
# - private_gcc.so (g++ 11.4, frame pointers left out) with `./build.sh gcc`;
# - global_register.so from global_register.c, and private_untabled.so from
#   private.cpp without unwind tables, by the same;
# - private.dll (MSVC 14.50, cl.exe 19.50, x64, under Wine with msvc-wine),
#   with the FH3 tables (`/d2FH4-`) and no PDB, with `./build.sh msvc`,
#   MSVC's bin/x64 on PATH and WINEPREFIX set. The callees come from an
#   import library made of callees.def.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++ -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-stack-protector \
        -fcf-protection=none -Wl,--build-id=none -o private_gcc.so private.cpp
    g++ -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-stack-protector \
        -fno-asynchronous-unwind-tables \
        -fcf-protection=none -Wl,--build-id=none -o private_untabled.so private.cpp
    gcc -O2 -fPIC -shared -nostdlib -fno-stack-protector \
        -fcf-protection=none -Wl,--build-id=none -o global_register.so global_register.c
    ;;
msvc)
    lib /nologo /machine:x64 /def:callees.def /out:callees.lib
    cl /nologo /O2 /EHs /GS- /MD /LD /d2FH4- /Brepro private.cpp /Fe:private.dll \
        /link /Brepro callees.lib
    rm -f private.obj private.lib private.exp callees.lib callees.exp
    ;;
esac
