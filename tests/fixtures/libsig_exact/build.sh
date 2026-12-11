#!/bin/sh
# Rebuild the libsig_exact fixtures (zig 0.17.1): the static library for
# x86-64 Linux (liblsx.a) and Windows (liblsx-win.a, MinGW ABI), and a
# stripped static program linking it for each (prog.elf, prog.exe).
set -eu
cd "$(dirname "$0")"
for t in linux windows; do
    case $t in
    linux) target=x86_64-linux-musl lib=liblsx.a out=prog.elf ;;
    windows) target=x86_64-windows-gnu lib=liblsx-win.a out=prog.exe ;;
    esac
    zig cc -target $target -O2 -fno-stack-protector -c lib.c -o lib-$t.o
    rm -f $lib
    zig ar rcs $lib lib-$t.o
    zig cc -target $target -O2 -fno-stack-protector -static -s prog.c $lib -o $out
    rm -f lib-$t.o
done
rm -f prog.pdb
