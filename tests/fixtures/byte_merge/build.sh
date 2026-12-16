#!/bin/sh
# Compile bytes.c with three compilers: bytes_gcc.so (gcc, x86-64 ELF),
# bytes_clang.so (zig cc, x86-64 ELF) and bytes_cl.dll (the Microsoft
# compiler under Wine, x86-64 PE). Checked with gcc 13.3, zig 0.17.1 and
# cl 19.50; MSVC defaults to /root/msvc.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
gcc -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s -o bytes_gcc.so "$here/bytes.c"
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o bytes_clang.so "$here/bytes.c"
cl=${MSVC:-/root/msvc}/bin/x64
"$cl/cl" /nologo /O2 /GS- /Brepro /c "$here/bytes.c" /Fobytes.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:bytes_cl.dll bytes.obj
rm -f bytes.obj bytes_cl.lib bytes_cl.exp
