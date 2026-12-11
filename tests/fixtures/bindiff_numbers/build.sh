#!/bin/bash
# Builds the pairs from nums.c with GCC (x86-64) and MSVC (x64, /O2 /GS- /LD).
# a -> b: the data moves (PAD). a -> c: a compare constant 0x2000 -> 0x2001.
# d -> e: the compare constant equals the table's address in each build.
# h -> i: the constant equals &wtable in each build (f_w).
# pies_*: stripped PIEs. pe_d/pe_e: KB is the table's address in each build.
set -e
T=$(printf "0x%x" $((0x$(gcc -x c -O2 -fPIC -shared -o /tmp/so_t nums.c && nm /tmp/so_t | grep " blob$" | cut -c1-16) + 16)))
gcc -x c -O2 -fPIC -shared -o so_a nums.c -DPAD=16
gcc -x c -O2 -fPIC -shared -o so_c nums.c -DPAD=16 -DK=0x2001
gcc -x c -O2 -fPIC -shared -o so_d nums.c -DPAD=16 -DK=$T
gcc -x c -O2 -fPIC -shared -o so_e nums.c -DPAD=4112 -DK=$(printf "0x%x" $((T + 0x1000)))
gcc -x c -O2 -fno-pic -no-pie -DMAIN -o exe_a nums.c -DPAD=16
gcc -x c -O2 -fno-pic -no-pie -DMAIN -o exe_b nums.c -DPAD=4112
gcc -x c -O2 -fno-pic -no-pie -DMAIN -o exe_c nums.c -DPAD=16 -DK=0x2001
gcc -x c -O2 -fPIE -pie -DMAIN -o pies_a nums.c -DPAD=16 && strip pies_a
gcc -x c -O2 -fPIE -pie -DMAIN -o pies_b nums.c -DPAD=4112 && strip pies_b
for v in h:16 i:4112; do n=${v%%:*}; P=${v#*:}
  gcc -x c -O2 -fPIE -pie -DMAIN -o /tmp/pie_t nums.c -DPAD=$P
  gcc -x c -O2 -fPIE -pie -DMAIN -o pie_$n nums.c -DPAD=$P -DK4=0x$(nm /tmp/pie_t | grep " wtable$" | cut -c1-16)
done
# MSVC (blob is at 0x18000e2e0 in both builds, so the table at +PAD):
#   cl /nologo /O2 /GS- /LD /TC /Fepe_a.dll nums.c /DPAD=16
#   cl /nologo /O2 /GS- /LD /TC /Fepe_b.dll nums.c /DPAD=4112
#   cl /nologo /O2 /GS- /LD /TC /Fepe_d.dll nums.c /DPAD=16 /DKB=0x18000e2f0ULL
#   cl /nologo /O2 /GS- /LD /TC /Fepe_e.dll nums.c /DPAD=4112 /DKB=0x18000f2f0ULL
# fld.c: a field and an element behind a named global change (a: F=b I=2,
# b: F=c I=3).
for k in so:"-fPIC -shared" pie:"-fPIE -pie -DMAIN" exe:"-fno-pic -no-pie -DMAIN"; do n=${k%%:*}; F=${k#*:}
  gcc -x c -O2 $F -o fld_${n}_a fld.c
  gcc -x c -O2 $F -DF=c -DI=3 -o fld_${n}_b fld.c
done
#   cl /nologo /O2 /GS- /LD /TC /Fefld_pe_a.dll fld.c
#   cl /nologo /O2 /GS- /LD /TC /DF=c /DI=3 /Fefld_pe_b.dll fld.c
