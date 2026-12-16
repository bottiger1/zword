#!/bin/sh
# Compile ops.c into ops.dll (x86-64 PE) with the Microsoft compiler
# (cl 19.50, run under Wine). /Brepro makes the build reproducible.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cl=${MSVC:-/root/msvc}/bin/x64
cd "$out"
"$cl/cl" /nologo /O2 /GS- /Brepro /c "$here/ops.c" /Foops.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:ops.dll ops.obj
rm -f ops.obj ops.lib ops.exp
