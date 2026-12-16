#!/bin/sh
# Compile upper.c with three compilers: upper_gcc.so (gcc, x86-64 ELF),
# upper_clang.so (zig cc, x86-64 ELF) and upper_cl.dll (the Microsoft
# compiler under Wine, x86-64 PE). Checked with gcc 13.3, zig 0.17.1 and
# cl 19.50; MSVC defaults to /root/msvc.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
gcc -O2 -shared -fPIC -nostdlib -o upper_gcc.so "$here/upper.c"
# zig cc finds the vector headers only with its C library.
zig cc -target x86_64-linux-gnu -O2 -shared -fPIC \
    -o upper_clang.so "$here/upper.c"
cl=${MSVC:-/root/msvc}/bin/x64
"$cl/cl" /nologo /O2 /GS- /Brepro /c "$here/upper.c" /Foupper.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:upper_cl.dll upper.obj
rm -f upper.obj upper_cl.lib upper_cl.exp
# loads.c, the wide loads (gcc 15.2, zig cc 0.17.1 and cl 19.50; clang
# without debug information, which would hold the build's paths).
gcc -O2 -shared -fPIC -nostdlib -o loads_gcc.so "$here/loads.c"
zig cc -target x86_64-linux-gnu -O2 -g0 -shared -fPIC \
    -o loads_clang.so "$here/loads.c"
"$cl/cl" /nologo /O2 /GS- /Brepro /c "$here/loads.c" /Foloads.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:loads_cl.dll loads.obj
rm -f loads.obj loads_cl.lib loads_cl.exp
