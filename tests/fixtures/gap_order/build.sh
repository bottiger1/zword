#!/bin/sh
# Compile order.c, base and EDIT, with the Microsoft compiler under Wine
# (x86-64 PE: order_cl_*.dll) and with gcc (x86-64 ELF: order_gcc_*.so,
# stripped of the symbol table). Checked with cl 19.50 and gcc 13.3;
# MSVC defaults to /root/msvc. cl places functions in
# an order of its own, so each function is a section of its own (/Gy) and
# the linker places them in the order of the source (/ORDER).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
cl=${MSVC:-/root/msvc}/bin/x64
for e in base edit; do
    def=; [ $e = edit ] && def=-DEDIT
    cldef=; [ $e = edit ] && cldef=/DEDIT
    {
        [ $e = base ] && printf 'go_moved\ngo_gone\n'
        for k in $(seq 0 17); do printf 'go_a%s\ngo_t%s\n' $k $k; done
        echo go_a18
        [ $e = edit ] && printf 'go_moved\ngo_added\n'
        true
    } > order_$e.txt
    "$cl/cl" /nologo /O2 /GS- /Gy /Brepro $cldef /c "$here/order.c" /Foorder.obj
    "$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro /OPT:REF /OPT:NOICF \
        /ORDER:@order_$e.txt /OUT:order_cl_$e.dll order.obj
    rm -f order.obj order_cl_$e.lib order_cl_$e.exp order_$e.txt
    gcc -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-ipa-icf \
        -fno-toplevel-reorder -fcf-protection=none -Wl,--build-id=none $def \
        -o order_gcc_${e}_n.so "$here/order.c"
    strip --strip-all -o order_gcc_$e.so order_gcc_${e}_n.so
    rm -f order_gcc_${e}_n.so
done
