#!/bin/sh
# Rebuild the libsig_msvc fixtures with cl 19.50 (MSVC 14.50, x64): each
# static library mylibN.lib and the program progN.exe that links it.
set -eu
cd "$(dirname "$0")"
for n in "" 2 3; do
    cl /nologo /c /O2 /GS- mylib$n.c
    lib /nologo mylib$n.obj
    cl /nologo /O2 /GS- prog$n.c mylib$n.lib
    rm -f mylib$n.obj prog$n.obj
done
