#!/bin/sh
# Compile wrap.c, base and EDIT, with gcc (x86-64 ELF: wrap_gcc_*.so
# stripped of the symbol table, so only the exported functions keep a
# name, and wrap_gcc_*_n.so with it) and with the
# Microsoft compiler under Wine (x86-64 PE). Checked with gcc 13.3 and
# cl 19.50; MSVC defaults to /root/msvc. two.S assembles with gcc and
# GNU as 2.42 the same two ways (two_gcc_*.so and two_gcc_*_n.so), and
# chain.S and sanjt.S likewise; sa_san.cc builds with clang 16 and sa_jt.c
# with gcc, linked in that order; igoto.c builds with gcc. plt_tail.c builds with gcc and clang 16 (CLANG,
# default clang-16), stripped.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
cl=${MSVC:-/root/msvc}/bin/x64
for e in base edit; do
    def=; [ $e = edit ] && def=-DEDIT
    gcc -O2 -shared -fPIC -nostdlib -Wl,--build-id=none $def \
        -o wrap_gcc_${e}_n.so "$here/wrap.c"
    strip --strip-all -o wrap_gcc_$e.so wrap_gcc_${e}_n.so
    cldef=; [ $e = edit ] && cldef=/DEDIT
    "$cl/cl" /nologo /O2 /GS- /Brepro $cldef /c "$here/wrap.c" /Fowrap.obj
    "$cl/link" /nologo /DLL /NOENTRY /NODEFAULTLIB /Brepro \
        /OUT:wrap_cl_$e.dll wrap.obj
    rm -f wrap.obj wrap_cl_$e.lib wrap_cl_$e.exp
    # Preprocessed apart (without line markers), and assembled to an object
    # of a fixed name: the symbol table names that file.
    gcc -E -P $def "$here/two.S" > two_$e.s
    as -o two_$e.o two_$e.s
    gcc -shared -nostdlib -Wl,--build-id=none -o two_gcc_${e}_n.so two_$e.o
    rm -f two_$e.s two_$e.o
    strip --strip-all -o two_gcc_$e.so two_gcc_${e}_n.so
    gcc -E -P $def "$here/chain.S" > chain_$e.s
    as -o chain_$e.o chain_$e.s
    gcc -shared -nostdlib -Wl,--build-id=none -o chain_gcc_${e}_n.so chain_$e.o
    rm -f chain_$e.s chain_$e.o
    strip --strip-all -o chain_gcc_$e.so chain_gcc_${e}_n.so
    gcc -E -P $def "$here/sanjt.S" > sanjt_$e.s
    as -o sanjt_$e.o sanjt_$e.s
    gcc -shared -nostdlib -Wl,--build-id=none -o sanjt_${e}_n.so sanjt_$e.o
    rm -f sanjt_$e.s sanjt_$e.o
    strip --strip-all -o sanjt_$e.so sanjt_${e}_n.so
done
"${CLANG:-clang-16}" -O2 -fPIC -fsanitize=function -c "$here/sa_san.cc" -o sa_san.o
for e in base edit; do
    def=; [ $e = edit ] && def=-DEDIT
    gcc -O2 -fPIC $def -c "$here/sa_jt.c" -o sa_jt_$e.o
    gcc -shared -nostdlib -Wl,--build-id=none -o sanf_${e}_n.so sa_san.o sa_jt_$e.o
    rm -f sa_jt_$e.o
    strip --strip-all -o sanf_$e.so sanf_${e}_n.so
done
rm -f sa_san.o
# igoto.c with gcc's defaults (CET on), stripped and not, and with SIZED.
for e in base edit; do
    def=; [ $e = edit ] && def=-DEDIT
    gcc -O2 -fPIC -shared -Wl,--build-id=none $def -o igoto_${e}_n.so "$here/igoto.c"
    strip --strip-all -o igoto_$e.so igoto_${e}_n.so
    gcc -O2 -fPIC -shared -Wl,--build-id=none -DSIZED $def -o igsz_${e}_n.so "$here/igoto.c"
    strip --strip-all -o igsz_$e.so igsz_${e}_n.so
done
for cc in gcc "${CLANG:-clang-16}"; do
    t=${cc%%-*}
    for e in base E1 E2; do
        def=; [ $e != base ] && def=-D$e
        $cc -O2 -fPIC -fcf-protection=none -shared -nostdlib -Wl,--build-id=none $def \
            -o plt_${t}_${e}_n.so "$here/plt_tail.c"
        strip --strip-all -o plt_${t}_$e.so plt_${t}_${e}_n.so
        rm -f plt_${t}_${e}_n.so
    done
done
