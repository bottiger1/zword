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
# vectors.c, lanes no scalar code is proven to have left (gcc 13.3, zig cc
# 0.17.1 and cl 19.50).
gcc -O2 -shared -fPIC -nostdlib -o vectors_gcc.so "$here/vectors.c"
zig cc -target x86_64-linux-gnu -O2 -g0 -shared -fPIC \
    -o vectors_clang.so "$here/vectors.c"
"$cl/cl" /nologo /O2 /GS- /Brepro /c "$here/vectors.c" /Fovectors.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:vectors_cl.dll vectors.obj
rm -f vectors.obj vectors_cl.lib vectors_cl.exp
# masks.c, 64-bit loads and repeated constants under a float lane (gcc
# 13.3 and cl 19.50; /Oi makes fabsf the instruction).
gcc -O2 -mssse3 -shared -fPIC -nostdlib -o masks_gcc.so "$here/masks.c"
"$cl/cl" /nologo /O2 /Oi /GS- /Brepro /c "$here/masks.c" /Fomasks.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:masks_cl.dll masks.obj
rm -f masks.obj masks_cl.lib masks_cl.exp
# nots.c, complements and constants over zero lanes and returns that
# disagree (gcc 13.3 and cl 19.50).
gcc -O2 -msse2 -shared -fPIC -nostdlib -o nots_gcc.so "$here/nots.c"
"$cl/cl" /nologo /O2 /Oi /GS- /Brepro /c "$here/nots.c" /Fonots.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:nots_cl.dll nots.obj
rm -f nots.obj nots_cl.lib nots_cl.exp
# signs.c, signs flipped over loaded lanes and constants that are moved (gcc
# 13.3 and cl 19.50).
gcc -O2 -msse2 -shared -fPIC -nostdlib -o signs_gcc.so "$here/signs.c"
"$cl/cl" /nologo /O2 /Oi /GS- /Brepro /c "$here/signs.c" /Fosigns.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OUT:signs_cl.dll signs.obj
rm -f signs.obj signs_cl.lib signs_cl.exp
# callers.c, what the callers of a negated number do with the lanes above it
# (cl 19.50; it needs the image's map for its static functions' addresses).
"$cl/cl" /nologo /O2 /Oi /GS- /Brepro /c "$here/callers.c" /Focallers.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro \
    /MAP:callers.map /OUT:callers_cl.dll callers.obj
rm -f callers.obj callers_cl.lib callers_cl.exp
# declared.cpp, results whose type the exported name says (cl 19.50).
"$cl/cl" /nologo /O2 /Oi /GS- /Brepro /c "$here/declared.cpp" /Fodeclared.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro \
    /MAP:declared.map /OUT:declared_cl.dll declared.obj
rm -f declared.obj declared_cl.lib declared_cl.exp
# folded.cpp, equal functions the linker keeps one body for (cl 19.50).
"$cl/cl" /nologo /O2 /Oi /GS- /Brepro /c "$here/folded.cpp" /Fofolded.obj
"$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro \
    /MAP:folded.map /OUT:folded_cl.dll folded.obj
rm -f folded.obj folded_cl.lib folded_cl.exp
