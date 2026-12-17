#!/bin/sh
# Builds the return_type_proofs fixtures (see README.md). ELF: gcc 11.4 and
# clang 20 on x86-64 Linux. PE: MSVC cl 14.50 (under Wine; CL names it) and
# mingw-w64 GCC 10. Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
CL="${CL:-cl}"
F="-O2 -fPIC -shared -nostdlib -fno-stack-protector -fcf-protection=none"
L="-O2 -fPIC -shared -fno-stack-protector -fcf-protection=none"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
msvc() {
    WINEDEBUG=-all "$CL" /nologo /O2 /GS- "$@"
}
for c in gcc clang; do $c $F -o "$out/vol_$c.so" "$here/vol.c"; done
cp "$here/vol.c" . && msvc /LD vol.c /link /noentry /nodefaultlib && cp vol.dll "$out/"
gcc $F -mrdrnd -o "$out/rd_gcc.so" "$here/rd.c"
gcc $L -o "$out/keep_gcc.so" "$here/keep.c"
x86_64-w64-mingw32-gcc -O2 -fno-builtin -shared -s -o "$out/keepw2_mingw.dll" "$here/keepw2.c"
gcc $L -o "$out/proto_gcc.so" "$here/proto.c" -lm
cp "$here/flt.c" . && msvc /MD /LD flt.c && cp flt.dll "$out/"
gcc $L -Wl,--unresolved-symbols=ignore-all -o "$out/arg_gcc.so" "$here/arg.c"
cp "$here/jmp.c" . && msvc /LD jmp.c /link /noentry /nodefaultlib && cp jmp.dll "$out/"
gcc $L -Wno-return-type -o "$out/noret_gcc.so" "$here/noret.c"
gcc $F -o "$out/inf_gcc.so" "$here/inf.c"
cp "$here/ctor.cpp" . && msvc /EHsc /MD /LD ctor.cpp && cp ctor.dll "$out/"
cp "$here/buy.cpp" . && msvc /EHsc /MD /LD buy.cpp && cp buy.dll "$out/"
cp "$here/pick.c" "$here/stored.c" . && msvc /LD pick.c /link /noentry /nodefaultlib \
    && msvc /LD stored.c /link /noentry /nodefaultlib pick.lib && cp stored.dll "$out/"
cp "$here/wrap.c" . && msvc /MD /LD wrap.c && cp wrap.dll "$out/"
cp "$here/leaf.c" . && WINEDEBUG=-all "$CL" /nologo /O1 /GS- /LD leaf.c /link /noentry /nodefaultlib \
    && cp leaf.dll "$out/"
gcc -shared -nostdlib -o "$out/hidden_elf.so" "$here/hidden_elf.s"
cp "$here/adjacent.c" . && msvc /LD adjacent.c /link /noentry /nodefaultlib && cp adjacent.dll "$out/"
gcc $F -o "$out/pair_gcc.so" "$here/pair.c"
gcc $F -o "$out/stored_sysv_gcc.so" "$here/stored_sysv.c"
gcc $F -fno-semantic-interposition -o "$out/pair2_gcc.so" "$here/pair2.c"
for o in O0 O2; do gcc ${F#-O2} -$o -o "$out/pair3_${o}_gcc.so" "$here/pair3.c"; done
gcc ${F#-O2} -O1 -fzero-call-used-regs=used-gpr -o "$out/pair3_hard_gcc.so" "$here/pair3.c"
cp "$here/crt.c" . && msvc /MD /LD crt.c && cp crt.dll "$out/" \
    && msvc /MT /DEXE /Fecrt_mt.exe crt.c && cp crt_mt.exe "$out/"
cp "$here/tail.c" . && msvc /LD tail.c /link /noentry /nodefaultlib && cp tail.dll "$out/"
for v in plain hard mixed; do
    case $v in hard) X=-fzero-call-used-regs=used-gpr ;; mixed) X=-DMIXED ;; *) X= ;; esac
    gcc ${F#-O2} -O1 $X -o "$out/zr_${v}_gcc.so" "$here/zr.c"
done
gcc ${F#-O2} -O1 -mavx -fzero-call-used-regs=used -o "$out/zravx_gcc.so" "$here/zravx.c"
