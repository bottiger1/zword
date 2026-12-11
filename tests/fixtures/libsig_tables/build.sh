#!/bin/sh
# Rebuild the libsig_tables fixtures: gcc 13.3 -O2 -fno-pie -no-pie (stripped
# programs) and cl 19.50 /O2 /GS- (lib9.lib, prog9.exe).
set -eu
cd "$(dirname "$0")"
for rtti in "" -fno-rtti; do
    suffix=${rtti:+-nortti}
    g++ -O2 -fno-pie $rtti -c lib6.cpp -o lib6.o
    rm -f lib6$suffix.a; ar rcs lib6$suffix.a lib6.o
    g++ -O2 -fno-pie -no-pie $rtti prog6.cpp lib6$suffix.a -o prog6$suffix.elf
    strip prog6$suffix.elf
done
gcc -O2 -fno-pie -c lib8.c -o lib8.o
rm -f lib8.a; ar rcs lib8.a lib8.o
for copy in 0 1; do
    out=prog8; [ $copy = 1 ] && out=prog8-copy
    gcc -O2 -fno-pie -no-pie -DCOPYONLY=$copy prog8.c lib8.a -o $out.elf
    strip $out.elf
done
gcc -O2 -fno-pie -c lib10.c -o lib10.o
rm -f lib10.a; ar rcs lib10.a lib10.o
for copy in 0 1; do
    out=prog10; [ $copy = 1 ] && out=prog10-copy
    gcc -O2 -fno-pie -no-pie -DCOPYONLY=$copy prog10.c lib10.a -o $out.elf
    strip $out.elf
done
gcc -O2 -fno-pie -c lib13.c -o lib13.o
gcc -O2 -fno-pie -c lib13a.c -o lib13a.o
rm -f lib13.a; ar rcs lib13.a lib13.o lib13a.o
for copy in 0 1; do
    out=prog13-copy; [ $copy = 1 ] && out=prog13
    gcc -O2 -fno-pie -no-pie -DCOPY=$copy prog13.c prog13x.c lib13.a -o $out.elf
    strip $out.elf
done
cl /nologo /c /O2 /GS- lib9.c
lib /nologo lib9.obj
cl /nologo /O2 /GS- prog9.c lib9.lib
cl /nologo /c /O2 /GS- /GR lib11.cpp
lib /nologo lib11.obj
for copy in 0 1; do
    out=prog11-copy; [ $copy = 1 ] && out=prog11
    cl /nologo /O2 /GS- /GR /DCOPY=$copy prog11.cpp lib11.lib /Fe:$out.exe
done
cl /nologo /c /O2 /GS- lib16a.c lib16b.c
lib /nologo /out:lib16.lib lib16a.obj lib16b.obj
for copy in 0 1; do
    out=prog16-copy; [ $copy = 1 ] && out=prog16
    cl /nologo /O2 /GS- /DCOPY=$copy prog16.c lib16.lib /Fe:$out.exe
done
rm -f lib6.o lib8.o lib10.o lib13.o lib13a.o lib9.obj prog9.obj lib11.obj prog11.obj lib16a.obj lib16b.obj prog16.obj
