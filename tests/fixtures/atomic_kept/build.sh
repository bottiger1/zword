#!/bin/sh
# Builds the ELF images from kept.c and reread.c with GCC 13 and, where cl is
# on the path, the DLLs with MSVC (x64; kept.c with /O2 only).
set -e
cd "$(dirname "$0")"
for level in O1 O2; do
    gcc-13 -$level -shared -fPIC -s -o kept_$level.so kept.c
    gcc-13 -$level -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o reread_$level.so reread.c
done
if command -v cl > /dev/null; then
    cl /nologo /O2 /GS- /LD kept.c /Fekept.dll
    for level in O1 O2; do
        cl /nologo /$level /GS- /LD reread.c /Fereread_$level.dll /link /nodefaultlib /entry:DllMain
    done
    rm -f kept.obj kept.lib kept.exp reread.obj reread_*.lib reread_*.exp
fi
