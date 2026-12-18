#!/bin/sh
# Compile tails.c with three compilers: tails_gcc.so (gcc, x86-64 ELF),
# tails_clang.so (zig cc, x86-64 ELF) and tails_cl.dll (the Microsoft
# compiler under Wine, x86-64 PE). Checked with gcc 13.3, zig 0.17.1 and
# cl 19.50; MSVC defaults to /root/msvc. join.c builds with gcc alone
# (join_gcc.so; checked with gcc 15.2).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
gcc -O2 -shared -fPIC -nostdlib -o tails_gcc.so "$here/tails.c"
zig cc -target x86_64-linux-gnu -O2 -shared -fPIC -nostdlib \
    -o tails_clang.so "$here/tails.c"
cl=${MSVC:-/root/msvc}/bin/x64
"$cl/cl" /nologo /O2 /GS- /Brepro /c "$here/tails.c" /Fotails.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:tails_cl.dll tails.obj
rm -f tails.obj tails_cl.lib tails_cl.exp
gcc -O2 -shared -fPIC -nostdlib -o join_gcc.so "$here/join.c"
# keep.c, a tail the layout keeps copied (gcc 13.3 at -O1).
gcc -O1 -shared -fPIC -nostdlib -o keep_gcc.so "$here/keep.c"
