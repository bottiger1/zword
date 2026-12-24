#!/bin/sh
# Build the fixtures of this directory from values.cpp:
# - values.so (g++ 13, -O2, DWARF), stripped.so with its debug information
#   apart in stripped.debug, symbols.so with its symbols alone, and slots.so
#   (-O0, DWARF) with `./build.sh gcc`, which builds passed_old.so and
#   passed_new.so from passed.cpp too (-O2, no DWARF);
# - values.dll and values.pdb (MSVC cl.exe /O2, x64, under Wine with
#   msvc-wine) and slots.dll and slots.pdb (/Od), with `./build.sh msvc`,
#   MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc() {
        g++-13 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
            -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
            -Wl,--build-id "$@"
    }
    gcc -g -O2 -o values.so values.cpp
    gcc -g -O0 -o slots.so values.cpp
    gcc -O2 -o passed_old.so passed.cpp
    gcc -O2 -DCHANGED -o passed_new.so passed.cpp
    objcopy --only-keep-debug values.so stripped.debug
    strip --strip-all -o stripped.so values.so
    strip --strip-debug -o symbols.so values.so
    ;;
msvc)
    for each in "values /O2" "slots /Od"; do
        set -- $each
        cl /nologo "$2" /Zi /GS- /GR- /LD /Brepro values.cpp "/Fe:$1.dll" \
            "/Fd:$1.obj.pdb" /link /Brepro /NODEFAULTLIB /DEBUG \
            /ENTRY:_DllMainCRTStartup "/PDB:$1.pdb" /PDBALTPATH:%_PDB%
        rm -f values.obj "$1.lib" "$1.exp" "$1.ilk" "$1.obj.pdb"
    done
    ;;
esac
