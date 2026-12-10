# Many unwind rows (FDEs) that name one LSDA whose call-site table has
# 4095 rows, each one byte long. usage: python3 shared_lsda_gen.py N > shared_lsda.s
import sys
n = int(sys.argv[1]); rows = 4095
print("\t.text")
for i in range(n):
    print(f"\t.globl f{i}\n\t.type f{i},@function\nf{i}:\n\t.cfi_startproc\n\t.cfi_personality 0x9b,DW.ref.pers\n\t.cfi_lsda 0x1b,.Lshared\n\tret\n\t.cfi_endproc\n\t.size f{i},.-f{i}")
print("\t.globl pers\n\t.type pers,@function\npers:\n\tret")
print("\t.section .gcc_except_table,\"a\",@progbits\n.Lshared:\n\t.byte 0xff\n\t.byte 0xff\n\t.byte 0x01")
print("\t.uleb128 .Lcs_end-.Lcs_begin\n.Lcs_begin:")
for r in range(rows):
    print(f"\t.uleb128 {r}\n\t.uleb128 1\n\t.uleb128 0\n\t.uleb128 0")
print(".Lcs_end:")
print("\t.hidden DW.ref.pers\n\t.weak DW.ref.pers\n\t.section .data.rel.local.DW.ref.pers,\"awG\",@progbits,DW.ref.pers,comdat\n\t.align 8\n\t.type DW.ref.pers,@object\n\t.size DW.ref.pers,8\nDW.ref.pers:\n\t.quad pers")
