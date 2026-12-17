#!/bin/sh
# Compile consts.c into consts.dll (x86-64 PE) with the Microsoft compiler
# under Wine: `cl /nologo /O2 /GS- /MD /LD /Brepro`, linked against the
# dynamic CRT so that malloc is an import. Checked with cl 19.50; MSVC
# defaults to /root/msvc. Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
cl=${MSVC:-/root/msvc}/bin/x64
WINEDEBUG=-all "$cl/cl" /nologo /O2 /GS- /MD /LD /Brepro "$here/consts.c" /Feconsts.dll \
    /link /Brepro /NOENTRY ucrt.lib
rm -f consts.obj consts.lib consts.exp
