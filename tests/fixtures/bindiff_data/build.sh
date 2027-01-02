#!/bin/sh
# Build the base program and every one-edit variant of places.c at -O0 and
# -O2 as freestanding position-independent x86-64 ELF executables with
# symbols. Needs zig (0.13 or later) on PATH. Run from this directory.
set -e
for o in O0 O2; do
  zig cc -target x86_64-linux-none -$o -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
    -Wl,--build-id=none -o places_${o}_base.elf places.c
  for e in glob order store elem member table pointers cases winit wtbl wswap big bigl wstr wstrr ptabw maj ucall utab cold coldb coldi vslot; do
    zig cc -target x86_64-linux-none -$o -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
      -Wl,--build-id=none -DEDIT_$e -o places_${o}_$e.elf places.c
  done
done
# Without symbols, for the cold parts: the bare block then lies in the
# extent the index gives the function before it. Needs binutils strip.
for o in O0 O2; do
  for e in base cold coldb coldi; do
    strip -o places_${o}_${e}_s.elf places_${o}_$e.elf
  done
done
# A shared library mapped from 0 that compares with a mapped number.
for e in base bound; do
  zig cc -target x86_64-linux-gnu -O2 -fPIC -shared -nostdlib -g0 -Wl,--build-id=none -DEDIT_$e \
    -o bounds_$e.so bounds.c
done
# C++ classes as shared libraries with no C++ runtime: with hidden symbols
# the code addresses the virtual tables directly; with default ones,
# through slots the loader binds (the tables are exported).
for o in O0 O2; do
  for vis in hidden default; do
    for e in base vins vswap ops; do
      zig c++ -target x86_64-linux-gnu -$o -fno-inline -fPIC -shared -nostdlib -nostdlib++ -fvisibility=$vis \
        -fno-exceptions -g0 -Wl,--build-id=none -DEDIT_$e -o classes_${vis}_${o}_$e.so classes.cpp
    done
  done
done
# A hidden table read through a GOT slot filled by a relative relocation
# (GOTPCREL without the relaxable form, so the linker keeps the slot).
for o in O0 O2; do
  for e in base ops; do
    zig cc -target x86_64-linux-none -$o -fPIC -shared -nostdlib -g0 -fno-sanitize=all -Wa,-mrelax-relocations=no \
      -Wl,--build-id=none -DEDIT_$e -o hidden_${o}_$e.so hidden.c hidden_use.c
  done
done
# Thread-local variables read in each model: general-dynamic (gd),
# initial-exec (ie) and local-dynamic (ld) shared objects, a local-exec
# (le) executable, stripped too (les), and descriptors (desc, ldesc for
# hidden variables); EDIT_tread reads another variable, EDIT_tval and
# EDIT_tz change an initial value, EDIT_tarr an element of an array.
Z="zig cc -target x86_64-linux-gnu -fno-sanitize=all -g0 -nostdlib -Wl,--build-id=none"
for o in O0 O2; do
  for e in base tread tval tz tarr; do
    $Z -$o -fPIC -shared -DEDIT_$e -o tls_${o}_gd_$e.so tls_def.c tls_use.c
    $Z -$o -fPIC -shared -ftls-model=initial-exec -DEDIT_$e -o tls_${o}_ie_$e.so tls_def.c tls_use.c
    $Z -$o -fPIC -shared -ftls-model=local-dynamic -DEDIT_$e -o tls_${o}_ld_$e.so tls_local.c
    $Z -$o -fPIC -shared -mtls-dialect=gnu2 -DEDIT_$e -o tls_${o}_desc_$e.so tls_def.c tls_use.c
    $Z -$o -fPIC -shared -mtls-dialect=gnu2 -DEDIT_$e -o tls_${o}_ldesc_$e.so tls_local.c
    $Z -$o -fno-pic -static -ftls-model=local-exec -DEDIT_$e -o tls_${o}_le_$e.elf tls_def.c tls_use.c tls_exe.c
    $Z -$o -fno-pic -static -ftls-model=local-exec -Wl,-s -DEDIT_$e -o tls_${o}_les_$e.elf tls_def.c tls_use.c tls_exe.c
  done
done
# folded.c: MSVC with its default identical-code folding (/OPT:ICF), and
# shared objects linked with lld and gold --icf=all, symbol table stripped
# (the dynamic one names the functions; the data has no name).
for e in base next; do D=""; [ $e = next ] && D="-DEDIT_next"
  zig cc -target x86_64-linux-gnu -O2 -fPIC -g0 -fno-sanitize=all -ffunction-sections $D -c -o folded_$e.o folded.c
  zig ld.lld -shared --icf=all -s --build-id=none -o folded_lld_$e.so folded_$e.o
  rm -f folded_$e.o
  gcc -O2 -fPIC -shared -nostdlib -ffunction-sections -fuse-ld=gold -Wl,--icf=all -Wl,-s \
    -Wl,--build-id=none $D -o folded_gold_$e.so folded.c
done
#   cl /nologo /O2 /GS- /LD /TC /Fefolded_pe_base.dll folded.c
#   cl /nologo /O2 /GS- /LD /TC /DEDIT_next /Fefolded_pe_next.dll folded.c
# prefix.c: two builds that differ in one instruction prefix per function
# (notrack, lock, gs, xacquire, rep).
for o in O0 O2; do for e in base prefix; do D=""; [ $e = prefix ] && D="-DEDIT_prefix"
  gcc -$o -fcf-protection=branch -mhle -fPIC -shared -nostdlib -Wl,--build-id=none $D -o prefix_${o}_$e.so prefix.c
done; done
# decor.c: two builds that differ in one AVX-512 operand decoration per
# function, from gcc and clang at O0 and O2.
for c in gcc clang; do for o in O0 O2; do for e in base decor; do D=""; [ $e = decor ] && D="-DEDIT_decor"
  $c -$o -fPIC -shared -nostdlib -Wl,--build-id=none $D -o decor_${c}_${o}_$e.so decor.c
done; done; done
# names_a.cpp, names_b.cpp: a shared object with overloads, a file-local
# helper in two units and a called function, as built (names_*.so) and
# stripped (names_*_s.so), with its symbol list (names_*.nm).
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  zig c++ -target x86_64-linux-gnu -O1 -fno-inline -fPIC -shared -nostdlib -nostdlib++ -fno-exceptions -g0 \
    -Wl,--build-id=none $D -o names_$e.so names_a.cpp names_b.cpp
  llvm-strip -o names_${e}_s.so names_$e.so 2>/dev/null || strip -o names_${e}_s.so names_$e.so
  nm names_$e.so | grep -E " [TtWw] " > names_$e.nm
done
# moves_a.cpp, moves_b.cpp: callers whose callee changes to another
# function printed alike, built and stripped as names_*, with symbol lists.
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  zig c++ -target x86_64-linux-gnu -O1 -fno-inline -fPIC -shared -nostdlib -nostdlib++ -fno-exceptions -g0 \
    -Wl,--build-id=none $D -o moves_$e.so moves_a.cpp moves_b.cpp
  llvm-strip -o moves_${e}_s.so moves_$e.so 2>/dev/null || strip -o moves_${e}_s.so moves_$e.so
  nm moves_$e.so | grep -E " [TtWw] " > moves_$e.nm
done
# filters_1.c, filters_2.c: builds A, S, C and S2 for diffs filtered by other
# diffs and by names (gcc, gold folding identical bodies).
for v in 0 1 2 3; do n=$(echo A S C S2 | cut -d' ' -f$((v+1)))
  gcc -O2 -fno-inline -ffunction-sections -fcf-protection=none -DVER=$v -c filters_1.c -o /tmp/filters_1_$n.o
  gcc -O2 -fno-inline -ffunction-sections -fcf-protection=none -DVER=$v -c filters_2.c -o /tmp/filters_2_$n.o
  gcc -fuse-ld=gold -Wl,--icf=all -Wl,--build-id=none /tmp/filters_1_$n.o /tmp/filters_2_$n.o -o filters_$n.elf
  rm -f /tmp/filters_1_$n.o /tmp/filters_2_$n.o
done
# A structure member added at the front, for the shifts view.
for e in base field; do
  zig cc -target x86_64-linux-none -O2 -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
    -Wl,--build-id=none -DEDIT_$e -o shifts_O2_$e.elf shifts.c
done
# shifts_many.c: more distinct shifts than one page, and 32-bit constants
# that cross zero (gcc).
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  gcc -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none $D -o shifts_many_$e.so shifts_many.c
done
# one_sided.cpp: slots and offsets that one function of a pair has alone
# (gcc, with symbols and stripped; MSVC).
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  g++ -O2 -fPIC -shared -nostdlib -fno-exceptions -fcf-protection=none -Wl,--build-id=none $D -o one_sided_$e.so one_sided.cpp
  strip -o one_sided_s_$e.so one_sided_$e.so
done
#   cl /nologo /O2 /GS- /GR- /LD /TP [/DEDIT_new] /Feone_sided_$e.dll one_sided.cpp /link /NOENTRY /NODEFAULTLIB /Brepro
# one_sided_forms.cpp: the same in other forms, and numbers that are no offset.
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  g++ -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none $D -o one_sided_forms_$e.so one_sided_forms.cpp
  strip one_sided_forms_$e.so
done
#   cl /nologo /O2 /EHs /GS- /GR- /MD /LD /TP [/DEDIT_new] /Feone_sided_forms_$e.dll one_sided_forms.cpp /link vcruntime.lib ucrt.lib /NOENTRY /Brepro
# one_sided_rows.cpp: functions in two unwind rows, members and steps in loops.
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  g++ -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none $D -o one_sided_rows_$e.so one_sided_rows.cpp
  strip one_sided_rows_$e.so
done
#   cl /nologo /O2 /GS- /GR- /LD /TP [/DEDIT_new] /Feone_sided_rows_$e.dll one_sided_rows.cpp /link /NOENTRY /NODEFAULTLIB /Brepro
# A function of 12,000 stores, more than the decompiler prints; the new
# build changes only the last 100. The source is written here and the
# images are kept compressed.
for e in base new; do N=0; [ $e = new ] && N=1
  awk -v new=$N 'BEGIN { print "void f_tail(volatile long *g, long x) {";
    for (i = 0; i < 12000; i++) printf "    g[%d] = x * %d + %d;\n", i % 4000, i * 29 + 9 + (new && i >= 11900 ? 7 : 0), i;
    print "}" }' > /tmp/cut_$e.c
  gcc -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none /tmp/cut_$e.c -o cut_$e.so
  gzip -9 -n -f cut_$e.so
  rm -f /tmp/cut_$e.c
done
# shifts_enc.c: shifts whose operands change encoding between builds (gcc).
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  gcc -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none $D -o shifts_enc_$e.so shifts_enc.c
done
# shifts_mix.c: pairs in a row that change a register too (gcc).
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  gcc -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none $D -o shifts_mix_$e.so shifts_mix.c
done
# shifts_mem.c: pairs in a row that change a RIP-relative, absolute or
# segment-prefixed memory operand too (gcc, Intel-syntax asm).
for e in base new; do D=""; [ $e = new ] && D="-DEDIT_new"
  gcc -O2 -fPIC -shared -masm=intel -fcf-protection=none -Wl,--build-id=none $D -o shifts_mem_$e.so shifts_mem.c
done
# The same function with 11,000 stores, which the decompiler prints whole:
# against cut_base only the old text is cut.
awk 'BEGIN { print "void f_tail(volatile long *g, long x) {";
  for (i = 0; i < 11000; i++) printf "    g[%d] = x * %d + %d;\n", i % 4000, i * 29 + 9, i;
  print "}" }' > /tmp/cut_short.c
gcc -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none /tmp/cut_short.c -o cut_short.so
gzip -9 -n -f cut_short.so
rm -f /tmp/cut_short.c
# A member offset that moves only in a cold part (t_cold.cold), with gcc;
# coldshift_br.c (at -O1) changes only a branch target.
for e in base field; do
  F="-fPIC -ffunction-sections -fno-stack-protector -fcf-protection=none -g0 -DEDIT_$e"
  gcc -O2 $F -c -o /tmp/coldshift_$e.o coldshift.c
  gcc -O1 $F -c -o /tmp/coldshift_br_$e.o coldshift_br.c
  gcc -shared -nostdlib -Wl,--build-id=none -Wl,--unresolved-symbols=ignore-all \
    -o coldshift_$e.so /tmp/coldshift_$e.o /tmp/coldshift_br_$e.o
  rm -f /tmp/coldshift_$e.o /tmp/coldshift_br_$e.o
done
# Read-only data in the executable segment (GNU ld -z noseparate-code),
# with gcc.
for e in base values; do
  gcc -O2 -fPIC -shared -nostdlib -g0 -Wl,--build-id=none -Wl,-z,noseparate-code -DEDIT_$e \
    -o rodata_code_$e.so rodata_code.c
done
# Three builds for the residue filter (except_same_change), with gcc.
for b in S X Y; do
  gcc -O2 -fPIC -shared -nostdlib -g0 -Wl,--build-id=none -DBUILD_$b -o residue_$b.so residue.c
done
# The same, over two units with statics of one name (gcc -O2).
for b in 0 1 2; do
  n=$(echo S X Y | cut -d' ' -f$((b + 1)))
  gcc -O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -DBUILD=$b -o residue_units_$n.so residue_units_1.c residue_units_2.c
done
# The same, with MSVC: an import of one name from two libraries. Built
# where cl is (residue_imp_lib.c gives la.dll/la.lib and lb.dll/lb.lib):
#   cl /nologo /O2 /GS- /LD /DLIBK=3 residue_imp_lib.c /Fe:la.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DLIBK=5 residue_imp_lib.c /Fe:lb.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DBUILD=0 residue_imp.c la.lib /Fe:residue_imp_S.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DBUILD=1 residue_imp.c la.lib /Fe:residue_imp_X.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DBUILD=2 residue_imp.c lb.lib la.lib /Fe:residue_imp_Y.dll /link /NOENTRY /NODEFAULTLIB
# A record whose slot the loader binds to a table by name (gcc): the
# table from another module, the image's own, another table, and the
# image's own beside a static table of the same name.
F="-O2 -fPIC -shared -g0 -Wl,--build-id=none"
gcc $F -o /tmp/libnamed_table.so named_table.c
gcc $F -o named_slot_shared.so named_slot.c -L/tmp -lnamed_table
gcc $F -o named_slot_own.so named_slot.c named_table.c
gcc $F -DTABLE=other_table -o named_slot_other.so named_slot.c -L/tmp -lnamed_table
gcc $F -o named_slot_dup.so named_slot.c named_table.c named_dup.c
rm -f /tmp/libnamed_table.so
# Tables the image defines, read through slots bound by name (gcc).
F="-O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none -Wl,--build-id=none"
for v in 1 2; do gcc $F -DVER=$v -o named_obj_$v.so named_obj.c; done
# imp_slot.c: the address of an import slot (MSVC, cl 19.50, la.dll and
# la.lib from residue_imp_lib.c as above). Built where cl is:
#   cl /nologo /O2 /GS- /LD /DSLOT=1 /DONE imp_slot.c la.lib /Fe:imp_slot_one_1.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DSLOT=2 /DONE imp_slot.c la.lib /Fe:imp_slot_one_2.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DSLOT=1 imp_slot.c la.lib /Fe:imp_slot_both_1.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DSLOT=2 imp_slot.c la.lib /Fe:imp_slot_both_2.dll /link /NOENTRY /NODEFAULTLIB
# rtti_forged.c: a table that starts like an RTTI locator (MSVC, cl
# 19.50). A first link with /DSELF=0 /MAP gives t's address; SELF is that
# less the preferred load address (0x2000 with cl 19.50):
#   cl /nologo /O2 /GS- /LD /DEDIT=1 /DSELF=0x2000 rtti_forged.c /Fe:rtti_forged_1.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DEDIT=2 /DSELF=0x2000 rtti_forged.c /Fe:rtti_forged_2.dll /link /NOENTRY /NODEFAULTLIB
# rtti_rdata.cpp: MSVC (cl 19.50) RTTI beside a table and unwind records.
# Built where cl is:
#   cl /nologo /O2 /GS- /MD /LD /EHsc /DEDIT_base rtti_rdata.cpp /Fe:rtti_rdata_base.dll
#   cl /nologo /O2 /GS- /MD /LD /EHsc /DEDIT_next rtti_rdata.cpp /Fe:rtti_rdata_next.dll
# vt_rdata.cpp: MSVC (cl 19.50) virtual tables with RTTI, without it
# (/GR-), and without base relocations (/FIXED). Built where cl is:
#   for e in base shift slot order; do
#     cl /nologo /O2 /GS- /MD /LD /DEDIT_$e vt_rdata.cpp /Fe:vt_$e.dll
#   done
#   for e in base shift; do
#     cl /nologo /O2 /GS- /MD /LD /GR- /DEDIT_$e vt_rdata.cpp /Fe:vt_nort_$e.dll
#     cl /nologo /O2 /GS- /MD /LD /DEDIT_$e vt_rdata.cpp /Fe:vt_fixed_$e.dll /link /FIXED
#   done
# vt_tail.cpp: an MSVC (cl 19.50) virtual table the linker lays right
# before a read-only table of function pointers. pk_text.cpp: a pointer at
# an odd offset of a packed read-only structure, whose low bytes read as
# text (K puts it at an address whose low 16 bits are 0x0050; the K=0
# build tells where pk_lo lies). Built where cl is:
#   for e in base swap; do
#     cl /nologo /O2 /GS- /MD /LD /std:c++17 /DEDIT_$e vt_tail.cpp /Fe:vt_tail_$e.dll
#   done
#   for e in base hi; do
#     cl /nologo /O2 /GS- /MD /LD /DK=0xDF30 /DEDIT_$e pk_text.cpp /Fe:pk_text_$e.dll
#   done
# text_tail.c: read-only tables whose first bytes read as text, read by
# index (cl 19.50, gcc 13.3, clang 16). packed_text.c: a packed structure
# of two characters and a pointer, in programs without base relocations.
# Built where cl, gcc and clang are:
#   for e in base next; do
#     cl /nologo /O2 /GS- /MD /LD /DEDIT_$e text_tail.c /Fe:text_tail_$e.dll
#     gcc -O2 -fPIC -shared -DEDIT_$e text_tail.c -o text_tail_gcc_$e.so
#     clang-16 -O2 -fPIC -shared -DEDIT_$e text_tail.c -o text_tail_clang_$e.so
#     cl /nologo /O2 /GS- /MD /DEDIT_$e packed_text.c /Fe:packed_text_$e.exe /link /FIXED
#     gcc -O2 -no-pie -fno-pie -fno-stack-protector -fcf-protection=none \
#       -DEDIT_$e packed_text.c -o packed_text_gcc_$e
#   done
# text_proof.c: text proven whole in the base build alone (a float
# follows it in the edit), with gcc 13 and clang 16, symbol tables
# stripped so that no data name bounds the text:
#   for e in base next; do
#     gcc -O2 -fPIC -shared -fno-toplevel-reorder -s -DEDIT_$e text_proof.c -o text_proof_gcc_$e.so
#     clang-16 -O2 -fPIC -shared -s -DEDIT_$e text_proof.c -o text_proof_clang_$e.so
#   done
# text_rows.c: arrays of fixed-width strings read by index, with MSVC
# and gcc 13 (symbol table stripped):
#   for e in base mid; do
#     cl /nologo /O2 /GS- /MD /LD /DEDIT_$e text_rows.c /Fe:text_rows_$e.dll
#     gcc -O2 -fPIC -shared -s -DEDIT_$e text_rows.c -o text_rows_gcc_$e.so
#   done
# text_index.c and text_vt.cpp: each built from two units of one source
# (cl 19.50). Built where cl is:
#   for e in base next; do
#     cl /nologo /O2 /GS- /MD /c /DEDIT_$e text_index.c /Fo:ti_a.obj
#     cl /nologo /O2 /GS- /MD /c /DEDIT_$e /DTEXT_INDEX_TABLE text_index.c /Fo:ti_b.obj
#     link /nologo /DLL ti_a.obj ti_b.obj /OUT:text_index_$e.dll
#   done
#   for e in base shift; do
#     cl /nologo /O2 /GS- /MD /c /DEDIT_$e text_vt.cpp /Fo:text_vt_a.obj
#     cl /nologo /O2 /GS- /MD /c /DEDIT_$e /DTEXT_VT_TABLE text_vt.cpp /Fo:text_vt_b.obj
#     link /nologo /DLL text_vt_a.obj text_vt_b.obj /OUT:text_vt_$e.dll
#   done
# vt_slot.cpp: MSVC (cl 19.50) virtual functions of the same code, which
# pair only by their callers. Built where cl is:
#   for e in base shift; do
#     cl /nologo /O2 /GS- /MD /LD /DEDIT_$e vt_slot.cpp /Fe:vt_slot_$e.dll
#   done
# vt_slot_elf.cpp: the same with gcc 13 (Itanium tables), stripped.
for e in base shift; do
  g++ -O2 -fPIC -shared -fvisibility=hidden -g0 -Wl,--build-id=none -DEDIT_$e \
    -o vt_slot_gcc_${e}_n.so vt_slot_elf.cpp
  strip --strip-all -o vt_slot_gcc_$e.so vt_slot_gcc_${e}_n.so
  rm -f vt_slot_gcc_${e}_n.so
done
# switch_rva.c: switches MSVC x64 compiles to tables of offsets from the
# image base, after each function's code (cl 19.50). Built where cl is:
#   for e in base swap two shift swapc; do
#     cl /nologo /O2 /GS- /LD /DEDIT_$e switch_rva.c /Fe:switch_rva_$e.dll /link /NOENTRY /NODEFAULTLIB
#   done
# switch_flow.c: switches whose image base register lives across calls,
# indexes a byte table, or serves two switches (cl 19.50). Built where cl is:
#   for e in base loop second byte b; do
#     cl /nologo /O2 /GS- /LD /DEDIT_$e switch_flow.c /Fe:switch_flow_$e.dll /link /NOENTRY /NODEFAULTLIB
#   done
# ver_use.c: an import at a symbol version (gcc): ver_lib.c as libver.so at
# VERS_A and at VERS_B, as libother.so at VERS_A (ext, efn and tab), and
# as libver.so with no versions.
F="-O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none -Wl,--build-id=none"
mkdir -p /tmp/ver/a /tmp/ver/b /tmp/ver/o /tmp/ver/p
echo 'VERS_A { global: ext; efn; tab; local: *; };' > /tmp/ver/a.map
echo 'VERS_B { global: ext; efn; tab; local: *; };' > /tmp/ver/b.map
gcc $F -Wl,-soname,libver.so -Wl,--version-script=/tmp/ver/a.map -o /tmp/ver/a/libver.so ver_lib.c
gcc $F -Wl,-soname,libver.so -Wl,--version-script=/tmp/ver/b.map -o /tmp/ver/b/libver.so ver_lib.c
gcc $F -Wl,-soname,libother.so -Wl,--version-script=/tmp/ver/a.map -o /tmp/ver/o/libother.so ver_lib.c
gcc $F -Wl,-soname,libver.so -o /tmp/ver/p/libver.so ver_lib.c
gcc $F -o ver_use_a.so ver_use.c -L/tmp/ver/a -lver
gcc $F -o ver_use_b.so ver_use.c -L/tmp/ver/b -lver
gcc $F -o ver_use_other.so ver_use.c -L/tmp/ver/o -lother
gcc $F -o ver_use_plain.so ver_use.c -L/tmp/ver/p -lver
rm -rf /tmp/ver
# ver_two.c: one image importing ext at two versions, against
# ver_two_lib.c built as libvt.so with ext at VERS_OLD and VERS_NEW.
mkdir -p /tmp/vt
printf 'VERS_OLD { global: ext; ext2; local: *; };\nVERS_NEW { global: ext; } VERS_OLD;\n' > /tmp/vt/v.map
gcc $F -Wl,--version-script=/tmp/vt/v.map -Wl,-soname,libvt.so -o /tmp/vt/libvt.so ver_two_lib.c
for e in 1 2 3; do gcc $F -DEDIT=$e -o ver_two_$e.so ver_two.c -L/tmp/vt -lvt; done
rm -rf /tmp/vt
# ver_mix.c: calls pinned to two versions of ext (ver_mix_lib.c as libvm.so,
# with no default version), and a plain call bound to ver_plain_lib.c's ext
# (libvp.so, no versions) in the second build.
mkdir -p /tmp/vm
printf 'VERS_OLD { global: ext; local: *; };\nVERS_NEW { global: ext; } VERS_OLD;\n' > /tmp/vm/v.map
gcc $F -Wl,--version-script=/tmp/vm/v.map -Wl,-soname,libvm.so -o /tmp/vm/libvm.so ver_mix_lib.c
gcc $F -Wl,-soname,libvp.so -o /tmp/vm/libvp.so ver_plain_lib.c
gcc $F -DEDIT=1 -o ver_mix_1.so ver_mix.c -L/tmp/vm -lvm
gcc $F -DEDIT=2 -Wl,--no-as-needed -o ver_mix_2.so ver_mix.c -L/tmp/vm -lvm -lvp
rm -rf /tmp/vm
# unit_twin_a.c and unit_twin_b.c: a static helper and static state of
# one name in two units; build 2 moves use() to the other unit and swaps
# the link order.
gcc -O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none -Wl,--build-id=none \
  -DEDIT=1 -o unit_twin_1.so unit_twin_a.c unit_twin_b.c
gcc -O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none -Wl,--build-id=none \
  -DEDIT=2 -o unit_twin_2.so unit_twin_b.c unit_twin_a.c
# static_copy.c: f calls ext_copy from static_copy_lib.c (libsc.so) in
# build 1 and the image's own copy (static_copy_lib.c with -DCOPY) in
# build 2; g calls ext_other in both.
mkdir -p /tmp/sc
gcc $F -Wl,-soname,libsc.so -o /tmp/sc/libsc.so static_copy_lib.c
gcc $F -DEDIT=1 -o static_copy_1.so static_copy.c -L/tmp/sc -lsc
gcc $F -DEDIT=2 -DCOPY -o static_copy_2.so static_copy.c static_copy_lib.c -L/tmp/sc -lsc
rm -rf /tmp/sc
# headerless.c: gold puts read-only data in the executable segment; the
# section headers are then removed.
for v in 1 2; do
  gcc -O2 -DV=$v -fPIC -ffunction-sections -fno-stack-protector -fcf-protection=none -g0 \
    -c -o /tmp/headerless_$v.o headerless.c
  gcc -shared -nostdlib -fuse-ld=gold -Wl,--unresolved-symbols=ignore-all -Wl,--build-id=none \
    -o /tmp/headerless_$v.so /tmp/headerless_$v.o
  llvm-objcopy --strip-sections /tmp/headerless_$v.so headerless_$v.so
  rm -f /tmp/headerless_$v.o /tmp/headerless_$v.so
done
# The same source linked by lld with --no-rosegment and no --eh-frame-hdr,
# section headers removed: only the dynamic symbol table says where the
# functions start. headerless_local_*: the same, with every symbol made
# local by a version script, so nothing does.
echo '{ local: *; };' > /tmp/headerless_local.map
for v in 1 2; do
  gcc -O2 -DV=$v -fPIC -fno-stack-protector -fcf-protection=none -g0 \
    -c -o /tmp/headerless_$v.o headerless.c
  ld.lld -shared -Bsymbolic --no-rosegment --unresolved-symbols=ignore-all --build-id=none \
    -o /tmp/headerless_lld_$v.so /tmp/headerless_$v.o
  llvm-objcopy --strip-sections /tmp/headerless_lld_$v.so headerless_lld_$v.so
  ld.lld -shared -Bsymbolic --no-rosegment --unresolved-symbols=ignore-all --build-id=none \
    --version-script=/tmp/headerless_local.map -o /tmp/headerless_local_$v.so /tmp/headerless_$v.o
  llvm-objcopy --strip-sections /tmp/headerless_local_$v.so headerless_local_$v.so
  rm -f /tmp/headerless_$v.o /tmp/headerless_lld_$v.so /tmp/headerless_local_$v.so
done
rm -f /tmp/headerless_local.map
# Two functions with the same instructions, one called through a table;
# EDIT_move moves them, EDIT_differ also changes one.
for o in O0 O2; do
  for e in base move differ; do
    zig cc -target x86_64-linux-none -$o -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
      -Wl,--build-id=none -DEDIT_$e -o twins_${o}_$e.elf twins.c
  done
done
# throwers.cpp (MSVC x64, cl 19.x):
#   for e in 1 2 3; do cl /nologo /O2 /GS- /EHsc /MD /LD /DEDIT=$e throwers.cpp /Fe:throwers_$e.dll; done
#   rm -f *.obj *.lib *.exp
# callee_twins.c: a caller that switches between two functions of the
# same code (zig cc -O2).
for e in 1 2; do
  zig cc -target x86_64-linux-none -O2 -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
    -Wl,--build-id=none -DEDIT=$e -o callee_twins_$e.elf callee_twins.c
done
# twin_fields.c: twin writers whose pairs alone say where a field went
# (zig cc -O2).
for e in 1 2; do
  zig cc -target x86_64-linux-none -O2 -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
    -Wl,--build-id=none -DEDIT=$e -o twin_fields_$e.elf twin_fields.c
done
# plt_pair.c: import stubs of the same bytes that jump through the slots
# of other imports (gcc, with plt_pair_lib.c as libpltp.so).
F="-O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none -Wl,--build-id=none"
mkdir -p /tmp/pltp
gcc $F -Wl,-soname,libpltp.so -o /tmp/pltp/libpltp.so plt_pair_lib.c
for e in 1 2; do gcc $F -DEDIT=$e -o plt_pair_$e.so plt_pair.c -L/tmp/pltp -lpltp; done
rm -rf /tmp/pltp
# The same where the lazy-binding entries stand apart from the stubs:
# ld.bfd's .plt.sec for objects built for IBT, and ld.lld's IBT PLT.
FI="-O2 -fPIC -nostdlib -g0 -fno-stack-protector -fcf-protection=full"
mkdir -p /tmp/pltp
gcc $FI -shared -Wl,--build-id=none -Wl,-soname,libpltp.so -o /tmp/pltp/libpltp.so plt_pair_lib.c
for e in 1 2; do
  gcc $FI -shared -Wl,--build-id=none -DEDIT=$e -o plt_pair_ibt_$e.so plt_pair.c -L/tmp/pltp -lpltp
  gcc $FI -c -DEDIT=$e -o /tmp/pltp/plt_pair_$e.o plt_pair.c
  zig ld.lld -shared -o plt_pair_lld_$e.so /tmp/pltp/plt_pair_$e.o -L/tmp/pltp -lpltp
done
rm -rf /tmp/pltp
# plt_def.c: the same with lazy entries of the library's own exports.
for e in 1 2; do
  gcc $FI -shared -Wl,--build-id=none -DEDIT=$e -o plt_def_ibt_$e.so plt_def.c
done
# own_call.c: calls through the PLT (IBT, lazy) or the GOT (-fno-plt) to
# the library's own export o_f, which moves to own_call_lib.c as an import
# (EDIT=2) or from version node V1 to V2.
mkdir -p /tmp/ownc
gcc $FI -shared -Wl,--build-id=none -Wl,-soname,libownc.so -o /tmp/ownc/libownc.so own_call_lib.c
for s in "ibt -fcf-protection=full" "lazy -fcf-protection=none"; do set -- $s
  gcc $FI $2 -shared -Wl,--build-id=none -DEDIT=1 -o own_call_$1_1.so own_call.c
  gcc $FI $2 -shared -Wl,--build-id=none -DEDIT=2 -o own_call_$1_2.so own_call.c -L/tmp/ownc -lownc
done
rm -rf /tmp/ownc
for s in "ver" "nopltver -fno-plt"; do set -- $s
  for v in 1 2; do
    gcc $FI $2 -shared -Wl,--build-id=none -Wl,--version-script=own_call_v$v.map -o own_call_$1_$v.so own_call.c
  done
done
# own_got.c, own_got_def.c: calls and reads through the GOT (-fno-plt) of
# the library's own exports: default (np), with a version script (ver: V1,
# or o_f and o_n in V2), and
# bound to its own definitions (-Bsymbolic --no-relax, RELATIVE slots).
for e in 1 2; do
  gcc $FI -fno-plt -shared -Wl,--build-id=none -DEDIT=$e -o own_got_np_$e.so own_got.c own_got_def.c
done
for v in 1 2; do
  gcc $FI -fno-plt -shared -Wl,--build-id=none -Wl,--version-script=own_got_v$v.map -o own_got_ver_$v.so own_got.c own_got_def.c
done
gcc $FI -fno-plt -shared -Wl,--build-id=none -Wl,-Bsymbolic -Wl,--no-relax -o own_got_bsym_1.so own_got.c own_got_def.c
# imp_ver.c: imports of imp_ver_lib.c linked with no version (n), in V1
# (v1), or moved to V2 (v2), or defined by the image itself (d): through
# .plt.sec (plt), a lazy .plt (lazy) and the GOT (noplt). imp_exe.c: the
# same library's variables and a function's address in a program with a
# fixed base, stripped too, where ld.bfd names no copied variable.
# imp_end.c and imp_many.c: programs that copy the variables of
# imp_end_lib.c, linked with the same three libraries. imp_fold.c: the same
# for imp_fold_lib.c, whose e_bytes imp_dist.c copies as well: -fno-pic
# (exe), a PIE (pie), and RIP-relative at a fixed base (rip). imp_two.c: two
# versions of one variable.
mkdir -p /tmp/impv
for v in n v1 v2 d; do
  map=; [ $v = v1 ] || [ $v = v2 ] && map=-Wl,--version-script=imp_ver_$v.map
  lib="-L/tmp/impv -limpv"; [ $v = d ] && lib=imp_ver_lib.c
  gcc $FI -shared -Wl,--build-id=none -Wl,-soname,libimpv.so $map -o /tmp/impv/libimpv.so imp_ver_lib.c
  gcc $FI -shared -Wl,--build-id=none -o imp_ver_plt_$v.so imp_ver.c $lib
  gcc $FI -fcf-protection=none -shared -Wl,-z,lazy -Wl,--build-id=none -o imp_ver_lazy_$v.so imp_ver.c $lib
  gcc $FI -fno-plt -shared -Wl,--build-id=none -o imp_ver_noplt_$v.so imp_ver.c $lib
  [ $v = d ] && continue
  gcc $FI -fno-pic -no-pie -Wl,--build-id=none -o imp_exe_sym_$v imp_exe.c $lib
  strip -o imp_exe_strip_$v imp_exe_sym_$v
done
for v in n v1 v2; do
  map=; [ $v = n ] || map=-Wl,--version-script=imp_ver_$v.map
  gcc $FI -shared -Wl,--build-id=none -Wl,-soname,libimpe.so $map -o /tmp/impv/libimpe.so imp_end_lib.c
  gcc $FI -fno-pic -no-pie -fuse-ld=gold -Wl,--build-id=none -o imp_end_$v imp_end.c -L/tmp/impv -limpe
  gcc $FI -fno-pic -no-pie -Wl,--build-id=none -o imp_many_exe_$v imp_many.c -L/tmp/impv -limpe
  gcc $FI -fPIE -pie -Wl,--build-id=none -o imp_many_pie_$v imp_many.c -L/tmp/impv -limpe
  # Linked twice: the constants of imp_fold.c take the addresses the first
  # link gives the copies.
  gcc $FI -shared -Wl,--build-id=none -Wl,-soname,libimpf.so $map -o /tmp/impv/libimpf.so imp_fold_lib.c
  at=0; bytes=0
  for pass in 1 2; do
    gcc $FI -fno-pic -no-pie -fuse-ld=gold -fno-stack-clash-protection -Wl,--build-id=none -DAT=$at -DBYTES=$bytes -o imp_fold_$v imp_fold.c -L/tmp/impv -limpf
    at=0x$(nm imp_fold_$v | sed -n 's/ . e_table.*//p'); bytes=0x$(nm imp_fold_$v | sed -n 's/ . e_bytes.*//p')
  done
  gcc $FI -fno-pic -no-pie -fuse-ld=gold -Wl,--build-id=none -o imp_dist_exe_$v imp_dist.c -L/tmp/impv -limpf
  gcc $FI -fPIE -pie -fuse-ld=gold -Wl,--build-id=none -o imp_dist_pie_$v imp_dist.c -L/tmp/impv -limpf
  gcc $FI -fPIE -no-pie -fuse-ld=gold -Wl,--build-id=none -DK=8000000 -o imp_dist_rip_$v imp_dist.c -L/tmp/impv -limpf
done
gcc $FI -shared -Wl,--build-id=none -Wl,-soname,libimp2.so -Wl,--version-script=imp_two.map -o /tmp/impv/libimp2.so imp_two_lib.c
gcc $FI -fno-pic -no-pie -fuse-ld=gold -Wl,--build-id=none -o imp_two_a imp_two.c -L/tmp/impv -limp2
gcc $FI -fno-pic -no-pie -fuse-ld=gold -Wl,--build-id=none -DEDIT -o imp_two_b imp_two.c -L/tmp/impv -limp2
rm -rf /tmp/impv
# own_read.c, own_read_def.c: every form of a read of such a slot: cmp,
# movq, movhps, push, and, sub, a 4-byte mov (o2), and add, vmovddup, vmovq,
# vpinsrq (v3); with the same builds: np, V1 (ver_1), o_f and o_n in V2
# (ver_2), and bsym.
for s in "o2 -O2" "v3 -O1 -ftree-slp-vectorize -march=x86-64-v3"; do set -- $s; n=$1; shift
  FR="$FI $* -fno-plt -shared -Wl,--build-id=none -Wl,--no-relax"
  gcc $FR -o own_read_${n}_np.so own_read.c own_read_def.c
  gcc $FR -Wl,-Bsymbolic -o own_read_${n}_bsym.so own_read.c own_read_def.c
  for v in 1 2; do
    gcc $FR -Wl,--version-script=own_read_v$v.map -o own_read_${n}_ver_$v.so own_read.c own_read_def.c
  done
done
# own_ifunc.c: calls and an address of the library's own exported indirect
# function, through the GOT (noplt) and the PLT (plt); the same builds, with
# i_f in V2 (ver_2).
for s in "noplt -fno-plt" "plt"; do set -- $s; n=$1; shift
  FR="$FI $* -shared -Wl,--build-id=none -Wl,--no-relax"
  gcc $FR -o own_ifunc_${n}_np.so own_ifunc.c
  gcc $FR -Wl,-Bsymbolic -o own_ifunc_${n}_bsym.so own_ifunc.c
  gcc $FR -Wl,--version-script=own_read_v1.map -o own_ifunc_${n}_ver_1.so own_ifunc.c
  gcc $FR -Wl,--version-script=own_ifunc_v2.map -o own_ifunc_${n}_ver_2.so own_ifunc.c
done
# own_resolver.c: calls of an indirect function (1), and of its resolver in
# its place (2), through their slots, with default binding (np) and
# -Bsymbolic (bsym).
for e in 1 2; do
  FR="$FI -fno-plt -DEDIT=$e -shared -Wl,--build-id=none -Wl,--no-relax"
  gcc $FR -o own_resolver_np_$e.so own_resolver.c
  gcc $FR -Wl,-Bsymbolic -o own_resolver_bsym_$e.so own_resolver.c
done
# own_unique.cc: a unique variable (uniq), a weak one (weak) and a plain one
# (plain), with default binding (np) and -Bsymbolic (bsym), which leaves the
# unique one bound by name, but looked up in the library first.
for s in "uniq" "weak -fno-gnu-unique" "plain -DPLAIN"; do set -- $s; n=$1; shift
  FR="$FI $* -std=c++17 -shared -Wl,--build-id=none -Wl,--no-relax"
  g++ $FR -o own_unique_${n}_np.so own_unique.cc
  g++ $FR -Wl,-Bsymbolic -o own_unique_${n}_bsym.so own_unique.cc
done
# own_tail.c, linked by gold: default (np), with a version script (ver).
FR="$FI -fno-plt -shared -fuse-ld=gold -Wl,--build-id=none"
gcc $FR -o own_tail_np.so own_tail.c own_read_def.c
gcc $FR -Wl,--version-script=own_read_v1.map -o own_tail_ver.so own_tail.c own_read_def.c
# own_table.c: tables the library exports, reached through the GOT: default
# (np, and np_edit), in V1 (ver_1) or V2 (ver_2), and bsym.
FR="$FI -fno-plt -fno-toplevel-reorder -shared -Wl,--build-id=none -Wl,--no-relax"
gcc $FR -o own_table_np.so own_table.c
gcc $FR -DEDIT -o own_table_np_edit.so own_table.c
gcc $FR -Wl,-Bsymbolic -o own_table_bsym.so own_table.c
for v in 1 2; do
  gcc $FR -Wl,--version-script=own_table_v$v.map -o own_table_ver_$v.so own_table.c
done
# plt_ver.c: stubs of one import name at two versions (ld.lld, with
# plt_ver_lib.c as libpltv.so).
mkdir -p /tmp/pltv
gcc $F -Wl,-soname,libpltv.so -Wl,--version-script=plt_ver_lib.map -o /tmp/pltv/libpltv.so plt_ver_lib.c
for e in 1 2 3; do
  gcc ${F/-shared/} -c -DEDIT=$e -o /tmp/pltv/plt_ver_$e.o plt_ver.c
  zig ld.lld -shared -o plt_ver_$e.so /tmp/pltv/plt_ver_$e.o -L/tmp/pltv -lpltv
done
rm -rf /tmp/pltv
# thunk_wrap.c: a function that is one jump through an import slot beside
# the stub of the same import (gcc -fno-plt wrapper, stripped); EDIT=3
# adds a second such wrapper.
mkdir -p /tmp/pltw
gcc $F -Wl,-soname,libpltp.so -o /tmp/pltw/libpltp.so plt_pair_lib.c
for e in 1 2 3; do
  gcc ${F/-shared/} -fno-plt -c -DPART=1 -DEDIT=$e -o /tmp/pltw/w1.o thunk_wrap.c
  gcc ${F/-shared/} -c -DPART=2 -DEDIT=$e -o /tmp/pltw/w2.o thunk_wrap.c
  gcc $F -o /tmp/pltw/thunk_wrap_$e.so /tmp/pltw/w1.o /tmp/pltw/w2.o -L/tmp/pltw -lpltp
  strip -o thunk_wrap_$e.so /tmp/pltw/thunk_wrap_$e.so
done
rm -rf /tmp/pltw
# ifunc_swap.c: stubs of indirect functions whose resolvers swap (EDIT=2)
# or stay (EDIT=3), with gcc and ld.bfd's IBT PLT (.plt.sec), gcc and
# gold, clang 16 and ld.bfd, and clang 16 and ld.lld.
FS="-O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -Wl,--build-id=none"
mkdir -p /tmp/plti
for e in 1 2 3; do
  gcc $FS -fcf-protection=full -DEDIT=$e -o ifunc_swap_bfd_$e.so ifunc_swap.c
  gcc $FS -fcf-protection=none -fuse-ld=gold -DEDIT=$e -o ifunc_swap_gold_$e.so ifunc_swap.c
  clang-16 $FS -fcf-protection=none -DEDIT=$e -o ifunc_swap_clang_$e.so ifunc_swap.c
  clang-16 ${FS/-shared/} -fcf-protection=none -c -DEDIT=$e -o /tmp/plti/ifunc_swap.o ifunc_swap.c
  zig ld.lld -shared -o ifunc_swap_lld_$e.so /tmp/plti/ifunc_swap.o
done
rm -rf /tmp/plti
# The same with MSVC import thunks (cl 19.50). Built where cl is:
#   cl /nologo /O2 /GS- /LD plt_pair_lib.c /Fe:ppl.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DEDIT=1 plt_pair.c ppl.lib /Fe:plt_pair_1.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DEDIT=2 plt_pair.c ppl.lib /Fe:plt_pair_2.dll /link /NOENTRY /NODEFAULTLIB
# and against the same exports from another library (ppm.dll):
#   cl /nologo /O2 /GS- /LD plt_pair_lib.c /Fe:ppm.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DEDIT=1 plt_pair.c ppm.lib /Fe:plt_pair_3.dll /link /NOENTRY /NODEFAULTLIB
# thunk_wrap.c with MSVC (a dllimport tail call beside the linker's thunk;
# no EDIT=3, as /OPT:ICF folds w2 into w):
#   for e in 1 2; do
#     cl /nologo /O2 /GS- /c /DPART=1 /DEDIT=$e thunk_wrap.c /Fo:w1.obj
#     cl /nologo /O2 /GS- /c /DPART=2 /DEDIT=$e thunk_wrap.c /Fo:w2.obj
#     link /nologo /DLL /NOENTRY /NODEFAULTLIB w1.obj w2.obj ppl.lib /OUT:thunk_wrap_$e.dll
#   done
# lut_a.c and lut_b.c: a read-only table that code indexes while other
# code reads one entry inside it (gcc, then MSVC, cl 19.50, where cl is).
F="-O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none -Wl,--build-id=none"
for e in 1 2; do gcc $F -DEDIT=$e -o lut_$e.so lut_a.c lut_b.c; done
#   cl /nologo /O2 /GS- /LD /DEDIT=1 lut_a.c lut_b.c /Fe:lut_1.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /DEDIT=2 lut_a.c lut_b.c /Fe:lut_2.dll /link /NOENTRY /NODEFAULTLIB
# wide_sw.c: a switch whose table runs past 512 entries, changed only past
# the 512th; rules_a.c and rules_b.c: a linker set walked from its start,
# whose first object's symbol is one entry's size (stripped and not);
# kvset_a.c and kvset_b.c: the same, gathered by a linker script (kvset.ld)
# into a section whose name is not a C identifier. With gcc and clang 16
# (CLANG).
CLANG=${CLANG:-clang-16}
for c in gcc $CLANG; do
  t=gcc; [ $c = gcc ] || t=clang
  for e in base edit; do
    def=; [ $e = edit ] && def=-DEDIT
    $c $F $def -o wide_${t}_$e.so wide_sw.c
    $c $F $def -o rules_${t}_${e}_n.so rules_a.c rules_b.c
    strip --strip-all -o rules_${t}_$e.so rules_${t}_${e}_n.so
    $c $F $def -Wl,-T,kvset.ld -o kvset_${t}_${e}_n.so kvset_a.c kvset_b.c
    strip --strip-all -o kvset_${t}_$e.so kvset_${t}_${e}_n.so
  done
done
# unit_init.c: four units, each with a static object of one name that only
# its constructor passes on (gcc and clang 16, CLANG): the units linked in
# one order (1), the same objects in the reverse order (2), and unit 2's
# constructor changed (3).
O=$(mktemp -d)
for c in gcc ${CLANG:-clang-16}; do
  t=gcc; [ $c = gcc ] || t=clang
  for e in 1 2; do
    for u in 1 2 3 4; do
      $c -O2 -fPIC -nostdlib -g0 -fno-stack-protector -fcf-protection=none -c \
        -DUNIT=$u -DSIZE=$((u*u*8+1)) -DEDIT=$e -o $O/ui_${e}_$u.o unit_init.c
    done
  done
  L="-shared -nostdlib -Wl,--build-id=none"
  $c $L -o unit_init_${t}_1.so $O/ui_1_1.o $O/ui_1_2.o $O/ui_1_3.o $O/ui_1_4.o
  $c $L -o unit_init_${t}_2.so $O/ui_1_4.o $O/ui_1_3.o $O/ui_1_2.o $O/ui_1_1.o
  $c $L -o unit_init_${t}_3.so $O/ui_2_1.o $O/ui_2_2.o $O/ui_2_3.o $O/ui_2_4.o
done
# twin_cycle.c and twin_chain.c: twins in a call cycle, and a chain of
# twins (zig cc and gcc).
for e in 1 2; do
  zig cc -target x86_64-linux-none -O2 -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 \
    -fno-sanitize=all -Wl,--build-id=none -DEDIT=$e -o twin_cycle_$e.elf twin_cycle.c
  gcc -O2 -fno-inline -fno-optimize-sibling-calls -fPIE -pie -nostdlib -ffreestanding \
    -fno-stack-protector -Wl,--build-id=none -DEDIT=$e -o twin_chain_$e.elf twin_chain.c
done
# unit_iface.c: six units, each with its own copies of two objects, of the
# functions that return them and of an entry that points to those, named
# alike (gcc and clang 16, CLANG): the base (1), unit 2 with an array
# before its objects (2), and unit 3's copy of a function changed too (3).
O=$(mktemp -d)
for c in gcc ${CLANG:-clang-16}; do
  t=gcc; [ $c = gcc ] || t=clang
  for e in 1 2 3; do
    pad=0; edit=0; [ $e -ge 2 ] && pad=1; [ $e = 3 ] && edit=1
    for u in 1 2 3 4 5 6; do
      $c -O2 -fPIC -nostdlib -g0 -fno-stack-protector -fcf-protection=none -c \
        -DUNIT=$u -DLAST=5 -DPAD=$pad -DEDIT=$edit -o $O/uf_${e}_$u.o unit_iface.c
    done
    $c -shared -nostdlib -Wl,--build-id=none -o unit_iface_${t}_$e.so \
      $O/uf_${e}_1.o $O/uf_${e}_2.o $O/uf_${e}_3.o $O/uf_${e}_4.o $O/uf_${e}_5.o $O/uf_${e}_6.o
  done
done
# unit_init_pe.cpp: eight units built from one file, each with an object of
# one name its dynamic initializer builds (cl 19.50, where cl is): the base
# (1), unit 3 with an array before its object (2), and unit 5's argument
# changed too (3). Each unit is a file that defines the macros and
# includes the source:
#   for e in 1 2 3; do
#     for u in 0 1 2 3 4 5 6 7; do
#       printf '#define UNIT %d\n#define FILL 123\n#define PAD %d\n#define EDIT %d\n#include "unit_init_pe.cpp"\n' \
#         $u $((e > 1)) $((e == 3)) > u$u.cpp
#     done
#     cl /nologo /O2 /GS- /c u0.cpp u1.cpp u2.cpp u3.cpp u4.cpp u5.cpp u6.cpp u7.cpp
#     link /nologo /DLL /NOENTRY /NODEFAULTLIB /OUT:unit_init_pe_$e.dll \
#       u0.obj u1.obj u2.obj u3.obj u4.obj u5.obj u6.obj u7.obj
#   done
# data_tail.c: a table in writable data whose last element changes from 5
# to 0 (1 -> 2), then is dropped (2 -> 3).
for e in 1 2 3; do
  gcc -O2 -fPIC -shared -nostdlib -g0 -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -DEDIT=$e -o data_tail_$e.so data_tail.c
done
# The same with no symbol table: the table has no size.
for e in 2 3; do strip -o data_tail_s$e.so data_tail_$e.so; done
# unit_fin.c: six units in one image, built with gcc: the base (1) and
# unit 2 with an array before its object (2).
for e in 1 2; do
  for u in 1 2 3 4 5 6; do
    gcc -O2 -fPIC -nostdlib -g0 -fno-stack-protector -fcf-protection=none \
      -DUNIT=$u -DPAD=$((e == 2)) -c -o $O/uq_${e}_$u.o unit_fin.c
  done
  gcc -shared -nostdlib -Wl,--build-id=none -o unit_fin_gcc_$e.so \
    $O/uq_${e}_1.o $O/uq_${e}_2.o $O/uq_${e}_3.o \
    $O/uq_${e}_4.o $O/uq_${e}_5.o $O/uq_${e}_6.o
done
# short_text.c: text the code takes the address of, stripped and not.
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $F $def -o short_text_${e}_n.so short_text.c
  strip --strip-all -o short_text_$e.so short_text_${e}_n.so
done
# ptr_text.c: a position-dependent executable whose read-only table of
# function pointers reads, in the base, as a character and a NUL; the
# edit only moves the function it points to.
P="-O2 -fno-pic -no-pie -static -nostdlib -g0 -fno-stack-protector -fcf-protection=none -Wl,--build-id=none -Wl,-e,pt_take"
gcc $P -Wl,--section-start=.pt_fn=0x410050 -o ptr_text_base.elf ptr_text.c
gcc $P -Wl,--section-start=.pt_fn=0x410080 -o ptr_text_edit.elf ptr_text.c
# cold_switch.c: a switch whose rare case gcc moves to a part that starts a
# frame of its own, entered only by the switch's table (stripped and not).
for e in 1 2; do
  gcc $F -DEDIT=$e -o cold_switch_${e}_n.so cold_switch.c
  strip --strip-all -o cold_switch_$e.so cold_switch_${e}_n.so
done
# cold_tally.c: rare paths in .cold parts that read tables of a symbol's
# size; the edit changes another function only (stripped and not).
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $F $def -o cold_tally_${e}_n.so cold_tally.c
  strip --strip-all -o cold_tally_$e.so cold_tally_${e}_n.so
done
# cold_plt.c: the same switch after a cold function sized so that the part
# starts where the lazy .plt entry's `push $0` bytes, read as an operand
# relative to the instruction, would name it.
for e in 1 2; do
  gcc $F -DTEN=7 -DSEVEN=4 -DEDIT=$e -o cold_plt_${e}_n.so cold_plt.c
  strip --strip-all -o cold_plt_$e.so cold_plt_${e}_n.so
done
# chained.c: MSVC (cl 19.50) /O2, a head with an unwind row of its own and
# the rest of the function in rows chained to it; the edit changes only the
# chained loop.
#   cl /nologo /O2 /GS- /LD /TC /Fechained_base.dll chained.c /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /TC /DEDIT /Fechained_edit.dll chained.c /link /NOENTRY /NODEFAULTLIB
# cold_leaf.c: frameless functions whose .cold parts have unwind rows like
# a function's own; the edit changes one part (stripped and not).
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $F $def -o cold_leaf_${e}_n.so cold_leaf.c
  strip --strip-all -o cold_leaf_$e.so cold_leaf_${e}_n.so
done
# jump_back.s: a block two functions jump to that jumps back into one of
# them; the edit changes the block (stripped and not).
for e in base edit; do
  def=; [ $e = edit ] && def=-Wa,--defsym=EDIT=1
  gcc $F $def -o jump_back_${e}_n.so jump_back.s
  strip --strip-all -o jump_back_$e.so jump_back_${e}_n.so
done
# shared_table.c, biased.c: not position independent, stripped and not.
# The unwind tables are what finds shared_table's callees in the stripped build.
NP="-O2 -fno-toplevel-reorder -fno-pie -no-pie -nostdlib -ffreestanding -fcf-protection=none -fno-stack-protector -Wl,--build-id=none"
for t in shared_table biased; do
  unwind=-fasynchronous-unwind-tables; [ $t = biased ] && unwind=-fno-asynchronous-unwind-tables
  for e in base edit; do
    def=; [ $e = edit ] && def=-DEDIT
    gcc $NP $unwind $def -o ${t}_${e}_n.elf $t.c
    strip --strip-all -o ${t}_$e.elf ${t}_${e}_n.elf
  done
done
# landing_pad.cpp: not position independent, with symbols. label_offsets.c:
# the same source as a PE image (MinGW) and an ELF one.
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  g++ -O1 -fno-toplevel-reorder -fno-pie -no-pie -fcf-protection=none -Wl,--build-id=none $def -o landing_pad_${e}_n.elf landing_pad.cpp
  gcc -O2 -fcf-protection=none -Wl,--build-id=none $def -o label_offsets_${e}_n.elf label_offsets.c
  x86_64-w64-mingw32-gcc -O2 -Wl,--no-insert-timestamp,--strip-debug $def -o label_offsets_$e.exe label_offsets.c
done
# cold_exit.c: as a position-dependent executable, frameless functions
# whose .cold parts return by themselves (no jump back); the edit changes
# one part, and a function another tail-calls (stripped and not).
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc -O2 -no-pie -nostdlib -g0 -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -Wl,-e,ce_sink $def -o cold_exit_${e}_n.elf cold_exit.c
  strip --strip-all -o cold_exit_$e.elf cold_exit_${e}_n.elf
done
# cold_twin.c: position-dependent, .cold parts of two instructions that a
# profile makes gcc split off, the same code in several functions (each pair
# stripped; value is compared with itself only).
T="-O2 -fno-pie -no-pie -g0 -fno-stack-protector -fcf-protection=none -fno-ipa-icf -fno-toplevel-reorder"
for k in value alone place; do
  kind=; [ $k = alone ] && kind=-DALONE; [ $k = place ] && kind=-DPLACES
  rm -f cold_twin.gcda
  gcc $T $kind -DTRAIN -fprofile-generate -c -o cold_twin.o cold_twin.c
  gcc $T -fprofile-generate -o cold_twin.train cold_twin.o
  ./cold_twin.train
  for e in base edit; do
    [ $k$e = valueedit ] && continue
    def=; [ $e = edit ] && def=-DEDIT
    gcc $T $kind $def -fprofile-use -c -o cold_twin.o cold_twin.c
    gcc $T -nostdlib -Wl,--build-id=none -Wl,-e,0x401000 -o cold_twin_${k}_${e}_n.elf cold_twin.o
    strip --strip-all -o cold_twin_${k}_$e.elf cold_twin_${k}_${e}_n.elf
  done
  rm -f cold_twin.gcda cold_twin.o cold_twin.train
done
rm -f cold_twin_*_edit_n.elf
# cond_tail.c: clang (zig 0.17.1) makes the tail calls of ct_one and ct_two
# conditional; the edit changes ct_many, which they call (stripped and not).
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  zig cc -target x86_64-linux-musl -Os -fomit-frame-pointer -fno-pie \
    -fno-stack-protector $def -c -o cond_tail.o cond_tail.c
  gcc -no-pie -nostdlib -Wl,--build-id=none -Wl,-e,ct_one -o cond_tail_${e}_n.elf cond_tail.o
  strip -g cond_tail_${e}_n.elf
  strip --strip-all -o cond_tail_$e.elf cond_tail_${e}_n.elf
  rm -f cond_tail.o
done
# cold_name.c: a .cold part at the address of a function without code (with
# all symbols, position-dependent; or with .dynsym alone, which keeps only
# that function's name), or folded by gold into a cold function that is the
# same code (all symbols, or none).
N="-O2 -g0 -nostdlib -fno-stack-protector -fcf-protection=none -Wl,--build-id=none -Wl,-e,cn_run"
F="-fno-pie -no-pie -ffunction-sections -fuse-ld=gold -Wl,--icf=all"
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $N -fno-pie -no-pie -DEMPTY $def -o cold_name_empty_${e}_n.elf cold_name.c
  gcc $N -fPIE -pie -rdynamic -DEMPTY $def -o cold_name_empty_$e.elf cold_name.c
  strip --strip-all cold_name_empty_$e.elf
  gcc $N $F $def -o cold_name_fold_${e}_n.elf cold_name.c
  strip --strip-all -o cold_name_fold_$e.elf cold_name_fold_${e}_n.elf
  gcc $N $F -DCALLED $def -o cold_name_called_${e}_n.elf cold_name.c
  strip --strip-all -o cold_name_called_$e.elf cold_name_called_${e}_n.elf
done
# cold_jump.c: position-dependent, cold parts that only an unconditional jump
# or a jump table enters (all symbols, or none); fold: gold folds one of them
# into a function that is called too.
B="-O2 -g0 -nostdlib -fno-pie -no-pie -fno-stack-protector -fcf-protection=none -Wl,--build-id=none"
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $B -Wl,-e,cj_main $def -o cold_jump_ld_${e}_n.elf cold_jump.c
  gcc $B -Wl,-e,cj_main -ffunction-sections -fuse-ld=gold -Wl,--icf=all \
    -DFOLD $def -o cold_jump_fold_${e}_n.elf cold_jump.c
  strip --strip-all -o cold_jump_ld_$e.elf cold_jump_ld_${e}_n.elf
  strip --strip-all -o cold_jump_fold_$e.elf cold_jump_fold_${e}_n.elf
done
# cold_pad.c: gold fills the gap behind the last cold part with zeros.
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $B -Wl,-e,cp_main -ffunction-sections -fuse-ld=gold $def \
    -o cold_pad_${e}_n.elf cold_pad.c
  strip --strip-all -o cold_pad_$e.elf cold_pad_${e}_n.elf
done
# jump_width.c: the same jump with a distance of one byte and of four.
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $B -Wl,-e,jw_main -fno-toplevel-reorder $def -o jump_width_${e}_n.elf jump_width.c
  strip --strip-all -o jump_width_$e.elf jump_width_${e}_n.elf
done
# cold_entry.c: jumps into a cold part that look like a tail call.
# jump_twins.c: the same code twice but for the distance of a jump.
# cold_mixed_a.c, cold_mixed_b.c: one object stripped of its local symbols
# before the link, one not (_n: neither).
for e in base edit; do
  def=; [ $e = edit ] && def=-DEDIT
  gcc $B -Wl,-e,ce2_main $def -o cold_entry_${e}_n.elf cold_entry.c
  strip --strip-all -o cold_entry_$e.elf cold_entry_${e}_n.elf
  gcc $B -Wl,-e,jt_main -fno-toplevel-reorder $def -o jump_twins_${e}_n.elf jump_twins.c
  strip --strip-all -o jump_twins_$e.elf jump_twins_${e}_n.elf
  gcc $B -c $def -o cold_mixed_a.o cold_mixed_a.c
  gcc $B -c -o cold_mixed_b.o cold_mixed_b.c
  gcc $B -Wl,-e,cx_main -o cold_mixed_${e}_n.elf cold_mixed_a.o cold_mixed_b.o
  strip -x cold_mixed_a.o
  gcc $B -Wl,-e,cx_main -o cold_mixed_$e.elf cold_mixed_a.o cold_mixed_b.o
  rm cold_mixed_a.o cold_mixed_b.o
done
# indirect.c: users of an indirect function and of its resolver, where the
# image binds both itself: -Bsymbolic (bsym), names a version script keeps
# local with a lazy PLT (local), with an IBT PLT bound at start-up (now),
# without a PLT (noplt) and by gold (gold), ld.lld (lld), static and
# static-pie programs; _s without symbols.
FN="-O2 -g0 -fno-stack-protector -fno-asynchronous-unwind-tables -nostdlib -Wl,--build-id=none -Wl,-z,noseparate-code"
FS="-fPIC -shared -Wl,--version-script=indirect.map"
for e in 1 2 3 4 5 6; do
  gcc $FN -DEDIT=$e -fPIC -shared -fcf-protection=none -Wl,-Bsymbolic -o indirect_bsym_$e.so indirect.c
  gcc $FN -DEDIT=$e $FS -fcf-protection=none -Wl,-z,lazy -o indirect_local_$e.so indirect.c
  gcc $FN -DEDIT=$e $FS -fcf-protection=full -Wl,-z,now -o indirect_now_$e.so indirect.c
  gcc $FN -DEDIT=$e $FS -fno-plt -fcf-protection=none -o indirect_noplt_$e.so indirect.c
  gcc ${FN% -Wl,-z,*} -DEDIT=$e $FS -fuse-ld=gold -o indirect_gold_$e.so indirect.c
  gcc ${FN%% -nostdlib*} -DEDIT=$e -fPIC -c -o /tmp/indirect.o indirect.c
  zig ld.lld -shared -Bsymbolic --build-id=none -o indirect_lld_$e.so /tmp/indirect.o
  gcc $FN -DEDIT=$e -DEXE -fno-pie -static -o indirect_static_$e.elf indirect.c
  gcc $FN -DEDIT=$e -DEXE -fPIE -static-pie -o indirect_static_pie_$e.elf indirect.c
  strip -o indirect_local_${e}_s.so indirect_local_$e.so
  strip -o indirect_static_${e}_s.elf indirect_static_$e.elf
done
rm /tmp/indirect.o
# indirect_deep.c: the same through data several pointers away: a shared
# object, a static PIE and a static program. _x: without the symbols of
# local functions.
for e in 1 2 3 4 5 6; do
  gcc $FN -DEDIT=$e -fPIC -shared -Wl,-Bsymbolic -o indirect_deep_so_$e.elf indirect_deep.c
  gcc $FN -DEDIT=$e -DEXE -fPIE -static-pie -o indirect_deep_static_pie_$e.elf indirect_deep.c
  gcc $FN -DEDIT=$e -DEXE -fno-pie -static -o indirect_deep_static_$e.elf indirect_deep.c
done
for m in so static_pie static; do
  for e in 1 3; do
    strip -x -o indirect_deep_${m}_${e}_x.elf indirect_deep_${m}_$e.elf
  done
done
# data_graph.c: data whose pointers meet at one object or at equal copies: a
# shared object, a static PIE and a static program.
for e in 1 2 3 4; do
  gcc $FN -DEDIT=$e -fPIC -shared -Wl,-Bsymbolic -o data_graph_so_$e.elf data_graph.c
  gcc $FN -DEDIT=$e -DEXE -fPIE -static-pie -Wl,-e,k_ring -o data_graph_static_pie_$e.elf data_graph.c
  gcc $FN -DEDIT=$e -DEXE -fno-pie -static -Wl,-e,k_ring -o data_graph_static_$e.elf data_graph.c
done
for e in 1 2; do
  gcc $FN -DEDIT=$e -fPIC -shared -Wl,-Bsymbolic -o data_limit_$e.elf data_limit.c
  gcc $FN -DEDIT=$e -fPIC -shared -Wl,-Bsymbolic -o data_rivals_$e.elf data_rivals.c
done
for e in 1 2 3 4; do
  gcc $FN -DEDIT=$e -fno-toplevel-reorder -fPIC -shared -Wl,-Bsymbolic -o data_cut_$e.elf data_cut.c
done
for e in 1 2 3 4 5; do
  gcc $FN -DEDIT=$e -fno-toplevel-reorder -fPIC -shared -Wl,-Bsymbolic -o data_floor_$e.elf data_floor.c
done
# By MSVC (cl 19.50), where cl is:
#   cl /nologo /O2 /GS- /LD /TC /DEDIT=$e data_graph.c /Fe:data_graph_$e.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /TC /DEDIT=$e data_cut.c /Fe:data_cut_$e.dll /link /NOENTRY /NODEFAULTLIB
#   cl /nologo /O2 /GS- /LD /TC /DEDIT=$e data_floor.c /Fe:data_floor_$e.dll /link /NOENTRY /NODEFAULTLIB
# runtime.cc, by g++ 13: with the C++ runtime imported (import), linked in
# and exported, so that its names are bound by name (own), and linked in and
# hidden, bound directly (hidden). _edit: with other constants; _replace: the
# program has its own operator delete. _s: stripped. The program's own names
# are hidden in all of them.
S='-O2 -fPIC -shared -fvisibility=hidden'
X='-nodefaultlibs -Wl,--start-group -l:libsupc++.a -l:libgcc_eh.a -l:libgcc.a -Wl,--end-group -lc'
g++ $S -o runtime_import.so runtime.cc
g++ $S -o runtime_import_edit.so -DEDIT runtime.cc
g++ $S -o runtime_own.so runtime.cc $X
g++ $S -o runtime_own_replace.so -DREPLACE runtime.cc $X
g++ $S -Wl,--exclude-libs,ALL -o runtime_hidden.so runtime.cc $X
g++ $S -Wl,--exclude-libs,ALL -o runtime_hidden_edit.so -DEDIT runtime.cc $X
strip -o runtime_hidden_s.so runtime_hidden.so
# runtime_other: operator delete is imported from another library's own.
printf '%s\n' '#include <new>' '#include <cstdlib>' \
  'void operator delete(void *at) noexcept { std::free(at); }' \
  'void operator delete(void *at, std::size_t) noexcept { std::free(at); }' > other.cc
g++ -O2 -fPIC -shared -o libother.so other.cc
g++ $S -o runtime_other.so runtime.cc -L. -lother
gzip -9nf runtime_*.so
# replaced.cc: without the program's operator new[] and delete[] (import);
# with them in an object between two members of archives the link names
# (behind); and between two functions of one archive by a file gold orders
# sections by (ordered).
for p in 1 2 3; do g++ -O2 -fPIC -fvisibility=hidden -DPART=$p -c -o replaced_$p.o replaced.cc; done
g++ -O2 -fPIC -fvisibility=hidden -ffunction-sections -DPART=2 -c -o replaced_2s.o replaced.cc
R='-shared -Wl,-Bsymbolic -nodefaultlibs -Wl,--exclude-libs,ALL'
E='-Wl,--start-group -l:libgcc_eh.a -l:libgcc.a -Wl,--end-group -lc'
g++ -shared -o replaced_import.so replaced_1.o replaced_3.o
g++ $R -o replaced_behind.so replaced_1.o -l:libsupc++.a replaced_2.o -l:libgcc_eh.a replaced_3.o -l:libsupc++.a $E
printf '%s\n' .text._ZNSt9bad_allocD2Ev .text._ZdaPv .text._ZdaPvm .text._ZNKSt9bad_alloc4whatEv > replaced.order
g++ -fuse-ld=gold $R -Wl,--section-ordering-file,replaced.order -o replaced_ordered.so replaced_1.o replaced_2s.o replaced_3.o -l:libsupc++.a $E
gzip -9nf replaced_*.so
# handlers.cc, by g++ 13: with the C++ runtime imported, and linked in and
# hidden (own); _edit: with EDIT. By cl 19.50, with __CxxFrameHandler4 and,
# by the older tables (fh3), __CxxFrameHandler3.
H='-O2 -std=c++14 -w -DSPECIFIED -fPIC -shared -fvisibility=hidden -Wl,-Bsymbolic'
for e in '' _edit; do
  g++ $H ${e:+-DEDIT} -o handlers$e.so handlers.cc
  g++ $H ${e:+-DEDIT} -Wl,--exclude-libs,ALL -o handlers_own$e.so handlers.cc $X
done
gzip -9nf handlers*.so
# noncall.cc, by g++ 13: the same two ways.
N='-O2 -fPIC -shared -fvisibility=hidden -fnon-call-exceptions -Wl,-Bsymbolic'
g++ $N -o noncall.so noncall.cc
g++ $N -DEDIT -Wl,--exclude-libs,ALL -o noncall_own_edit.so noncall.cc $X
gzip -9nf noncall*.so
# special.cc: with the function of PART 2 in another library (import), and
# in an object between two members of the runtime's archive (between).
for p in 1 2 3; do g++ -O2 -fPIC -fvisibility=hidden -DPART=$p -DEDIT -c -o special_$p.o special.cc; done
g++ -O2 -fPIC -shared -DPART=2 -o libspecial.so special.cc
g++ -shared -o special_import.so special_1.o special_3.o -L. -lspecial
g++ $R -o special_between.so special_1.o -l:libsupc++.a special_2.o special_3.o -l:libsupc++.a $E
gzip -9nf special_*.so
# Where cl is:
#   for e in '' _edit; do for h in '' _fh3; do
#     cl /nologo /O2 /EHsc /MD /LD ${h:+/d2FH4-} ${e:+/DEDIT} /Brepro /Tp handlers.cc /Fe:handlers$h$e.dll /link /Brepro
#   done; done
# pointers.cc, by g++ 13; and by cl 19.50.
for e in base moved body slot grown_class entry grown_table text behind constructor thread handler initial; do
  g++ -O2 -std=c++17 -w -fPIC -shared -fvisibility=hidden -Wl,-Bsymbolic -DEDIT_$e -o pointers_$e.so pointers.cc
  # cl /nologo /O2 /std:c++17 /EHsc /MD /LD /w /DEDIT_$e /Brepro /Tp pointers.cc /Fe:pointers_$e.dll /link /Brepro
done
gzip -9nf pointers_*.so

# bound.cc, by g++ 13: calls bound by name, and by -Bsymbolic to the address.
S="-O2 -g0 -fPIC -shared -nostdlib -Wl,--hash-style=gnu"
g++ $S -o bound_name.so bound.cc
g++ $S -Wl,-Bsymbolic -o bound_direct.so bound.cc
g++ $S -Wl,-Bsymbolic -o bound_direct_edit.so -DEDIT bound.cc
gzip -9nf bound_*.so

# neighbours.cc, by g++ 13: 1 to 4 without symbols; 5 to 14 with them, and
# with the runtime of another library (import) and the image's own (own).
N='-O2 -w -fPIC -shared -fvisibility=hidden'
for e in '' _edit; do
  D="${e:+-DEDIT}"
  for c in 1 2 3; do g++ $N -s -DCASE=$c $D -o neighbours_$c$e.so neighbours.cc; done
  for p in 1 2; do g++ $N -c -DCASE=4 -DPART=$p $D -o neighbours_part$p.o neighbours.cc; done
  g++ $N -s -o neighbours_4$e.so neighbours_part1.o neighbours_part2.o
  for p in 1 2; do g++ $N -c -DCASE=8 -DPART=$p $D -o neighbours_part$p.o neighbours.cc; done
  g++ $N -o neighbours_8$e.so neighbours_part1.o neighbours_part2.o
  for c in 5 6 7 9 10 11 12 13 14; do g++ $N -DCASE=$c $D -o neighbours_$c$e.so neighbours.cc; done
done
for c in 5 6; do
  g++ $N -DRUNTIME -DCASE=$c -o neighbours_${c}_import.so neighbours.cc
  g++ $N -DRUNTIME -DCASE=$c -DEDIT -Wl,--exclude-libs,ALL -o neighbours_${c}_own_edit.so neighbours.cc $X
done
g++ $N -c -DRUNTIME -DCASE=8 -DPART=1 -o neighbours_part1.o neighbours.cc
g++ $N -c -DRUNTIME -DCASE=8 -DPART=2 -o neighbours_part2.o neighbours.cc
g++ $N -o neighbours_8_import.so neighbours_part1.o neighbours_part2.o
g++ $N -c -DRUNTIME -DCASE=8 -DPART=1 -DEDIT -o neighbours_part1.o neighbours.cc
g++ $N -Wl,--exclude-libs,ALL -o neighbours_8_own_edit.so neighbours_part1.o neighbours_part2.o $X
gzip -9nf neighbours_*.so
# Where cl is:
#   for c in 1 2 3; do for e in '' _edit; do
#     cl /nologo /O2 /std:c++17 /EHsc /MD /LD /w /DCASE=$c ${e:+/DEDIT} /Brepro /Tp neighbours.cc /Fe:neighbours_$c$e.dll /link /Brepro
#   done; done; gzip -9n neighbours_*.dll

# table_rest.c and table_banks.c, by g++ 13's gcc. All but the functions is
# hidden, so level is reached by its address where the compiler loaded that
# from the GOT.
echo '{ global: step_at; set_step; fifth; read_level; set_level; weight_behind; set_head; weigh_last; current_word; set_word; local: *; };' > table_rest.map
R='-O2 -fPIC -shared -nostdlib -fno-toplevel-reorder'
for e in 0 1 2 3; do gcc $R -Wl,--version-script=table_rest.map -s -DEDIT=$e -o table_rest_$e.so table_rest.c; done
gcc $R -fvisibility=hidden -s -o table_banks_0.so table_banks.c
gcc $R -fvisibility=hidden -s -DEDIT -o table_banks_1.so table_banks.c
rm table_rest.map
# slot_hooks.c, by the same gcc.
for e in 0 1; do gcc -O2 -fPIC -shared -nostdlib -s -DEDIT=$e -o slot_hooks_$e.so slot_hooks.c; done
# Where cl is:
#   for e in 0 1 2; do cl /nologo /O2 /LD /GS- /DEDIT=$e /Tc table_rest.c /Fe:table_rest_$e.dll /link /Brepro /NOENTRY /NODEFAULTLIB; done
# call_chain.c, twin_calls.c and twin_counters.c, by the same gcc, and where cl is by cl.
for s in call_chain twin_calls twin_counters; do
  gcc -O2 -fPIC -shared -nostdlib -s -Wl,--build-id=none -o ${s}_0.so $s.c
  gcc -O2 -fPIC -shared -nostdlib -s -Wl,--build-id=none -DEDIT -o ${s}_1.so $s.c
done
#   for s in call_chain twin_calls twin_counters; do
#     cl /nologo /O2 /LD /GS- /Tc $s.c /Fe:${s}_0.dll /link /Brepro /NOENTRY /NODEFAULTLIB
#     cl /nologo /O2 /LD /GS- /DEDIT /Tc $s.c /Fe:${s}_1.dll /link /Brepro /NOENTRY /NODEFAULTLIB
#   done
# twin_members.c, by the same gcc: a program, whose code names its data by address.
for e in 0 1 2; do gcc -O2 -fPIE -pie -nostdlib -rdynamic -e get_state -s -Wl,--build-id=none -DEDIT=$e -o twin_members_$e twin_members.c; done
