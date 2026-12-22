#!/bin/sh
# Builds the images of shared_code. MSVC 14.50 (cl.exe 19.50.35741, x64) runs
# under Wine with msvc-wine; needs GCC 13 as well.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /GS- /LD /MD /Brepro shared.c calls.c /Fe:shared.dll /link /Brepro
gcc-13 -O2 -shared -fPIC -s -o shared.so shared.c calls.c
rm -f ./*.obj ./*.lib ./*.exp
