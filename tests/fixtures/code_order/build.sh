#!/bin/sh
# Builds the images of code_order. MSVC 14.50 (cl.exe 19.50.35741, x64) runs
# under Wine with msvc-wine; needs GCC 13 as well.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /GS- /LD /MD /Brepro order.c calls.c /Fe:order.dll /link /Brepro
gcc-13 -O2 -shared -fPIC -s -o order.so order.c calls.c
cl /nologo /O2 /GS- /LD /MD /Brepro loops.c calls.c /Fe:loops.dll /link /Brepro
gcc-13 -O2 -shared -fPIC -s -o loops.so loops.c calls.c
cl /nologo /O2 /GS- /LD /MD /Brepro conditions.c calls.c /Fe:conditions.dll /link /Brepro
gcc-13 -O2 -shared -fPIC -s -o conditions.so conditions.c calls.c
rm -f ./*.obj ./*.lib ./*.exp
