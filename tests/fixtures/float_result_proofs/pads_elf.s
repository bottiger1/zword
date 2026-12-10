# g++ 11.4 -O2 -fnon-call-exceptions -fPIC -fno-asynchronous-unwind-tables -masm=intel -S
# of this C++ (kept here as assembly so that build.sh needs only zig):
#   // -fnon-call-exceptions: the store in guarded may throw (a signal handler
#   // that throws), and its landing pad returns 2.0. On the normal path XMM0
#   // is not touched: d is returned.
#   #define LOCAL static __attribute__((noinline, noclone))
#   LOCAL double guarded(double d, int *p) {
#       try {
#           *p = 1;
#       } catch (...) {
#           return 2.0;
#       }
#       return d;
#   }
#   LOCAL double plain(double d, int *p) {
#       *p = 1;
#       return d;
#   }
#   LOCAL double use_d(double x) { return x * x; }
#   // r is what guarded returned: d, or 2.0 after an exception.
#   extern "C" double k_pad(double d, int *p) { double r = guarded(d, p); return use_d(r) + 1.0; }
#   // Counter-case: no landing pad.
#   extern "C" double k_plain(double d, int *p) { double r = plain(d, p); return use_d(r) + 1.0; }
	.intel_syntax noprefix
	.text
	.p2align 4
	.type	_ZL5plaindPi, @function
_ZL5plaindPi:
.LFB1:
	.cfi_startproc
	mov	DWORD PTR [rdi], 1
	ret
	.cfi_endproc
.LFE1:
	.size	_ZL5plaindPi, .-_ZL5plaindPi
	.p2align 4
	.type	_ZL5use_dd, @function
_ZL5use_dd:
.LFB2:
	.cfi_startproc
	mulsd	xmm0, xmm0
	ret
	.cfi_endproc
.LFE2:
	.size	_ZL5use_dd, .-_ZL5use_dd
	.section	.text.unlikely,"ax",@progbits
.LCOLDB1:
	.text
.LHOTB1:
	.p2align 4
	.type	_ZL7guardeddPi, @function
_ZL7guardeddPi:
.LFB0:
	.cfi_startproc
	.cfi_personality 0x9b,DW.ref.__gxx_personality_v0
	.cfi_lsda 0x1b,.LLSDA0
.LEHB0:
	sub	rsp, 8
	.cfi_def_cfa_offset 16
.LEHE0:
.LEHB1:
	mov	DWORD PTR [rdi], 1
.LEHE1:
.L8:
.LEHB2:
	add	rsp, 8
	.cfi_remember_state
	.cfi_def_cfa_offset 8
.LEHE2:
	ret
.L7:
	.cfi_restore_state
	endbr64
	mov	rdi, rax
	jmp	.L5
	.globl	__gxx_personality_v0
	.section	.gcc_except_table,"a",@progbits
	.align 4
.LLSDA0:
	.byte	0xff
	.byte	0x9b
	.uleb128 .LLSDATT0-.LLSDATTD0
.LLSDATTD0:
	.byte	0x1
	.uleb128 .LLSDACSE0-.LLSDACSB0
.LLSDACSB0:
	.uleb128 .LEHB0-.LFB0
	.uleb128 .LEHE0-.LEHB0
	.uleb128 0
	.uleb128 0
	.uleb128 .LEHB1-.LFB0
	.uleb128 .LEHE1-.LEHB1
	.uleb128 .L7-.LFB0
	.uleb128 0x1
	.uleb128 .LEHB2-.LFB0
	.uleb128 .LEHE2-.LEHB2
	.uleb128 0
	.uleb128 0
.LLSDACSE0:
	.byte	0x1
	.byte	0
	.align 4
	.long	0

.LLSDATT0:
	.text
	.cfi_endproc
	.section	.text.unlikely
	.cfi_startproc
	.cfi_personality 0x9b,DW.ref.__gxx_personality_v0
	.cfi_lsda 0x1b,.LLSDAC0
	.type	_ZL7guardeddPi.cold, @function
_ZL7guardeddPi.cold:
.LFSB0:
.L5:
	.cfi_def_cfa_offset 16
	call	__cxa_begin_catch@PLT
.LEHB3:
	call	__cxa_end_catch@PLT
.LEHE3:
	movsd	xmm0, QWORD PTR .LC0[rip]
	jmp	.L8
	.cfi_endproc
.LFE0:
	.section	.gcc_except_table
	.align 4
.LLSDAC0:
	.byte	0xff
	.byte	0x9b
	.uleb128 .LLSDATTC0-.LLSDATTDC0
.LLSDATTDC0:
	.byte	0x1
	.uleb128 .LLSDACSEC0-.LLSDACSBC0
.LLSDACSBC0:
	.uleb128 .LEHB3-.LCOLDB1
	.uleb128 .LEHE3-.LEHB3
	.uleb128 0
	.uleb128 0
.LLSDACSEC0:
	.byte	0x1
	.byte	0
	.align 4
	.long	0

.LLSDATTC0:
	.section	.text.unlikely
	.text
	.size	_ZL7guardeddPi, .-_ZL7guardeddPi
	.section	.text.unlikely
	.size	_ZL7guardeddPi.cold, .-_ZL7guardeddPi.cold
.LCOLDE1:
	.text
.LHOTE1:
	.p2align 4
	.globl	k_pad
	.type	k_pad, @function
k_pad:
.LFB3:
	.cfi_startproc
	endbr64
	sub	rsp, 8
	.cfi_def_cfa_offset 16
	call	_ZL7guardeddPi
	call	_ZL5use_dd
	addsd	xmm0, QWORD PTR .LC2[rip]
	add	rsp, 8
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE3:
	.size	k_pad, .-k_pad
	.p2align 4
	.globl	k_plain
	.type	k_plain, @function
k_plain:
.LFB4:
	.cfi_startproc
	endbr64
	sub	rsp, 8
	.cfi_def_cfa_offset 16
	call	_ZL5plaindPi
	call	_ZL5use_dd
	addsd	xmm0, QWORD PTR .LC2[rip]
	add	rsp, 8
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE4:
	.size	k_plain, .-k_plain
	.section	.rodata.cst8,"aM",@progbits,8
	.align 8
.LC0:
	.long	0
	.long	1073741824
	.align 8
.LC2:
	.long	0
	.long	1072693248
	.hidden	DW.ref.__gxx_personality_v0
	.weak	DW.ref.__gxx_personality_v0
	.section	.data.rel.local.DW.ref.__gxx_personality_v0,"awG",@progbits,DW.ref.__gxx_personality_v0,comdat
	.align 8
	.type	DW.ref.__gxx_personality_v0, @object
	.size	DW.ref.__gxx_personality_v0, 8
DW.ref.__gxx_personality_v0:
	.quad	__gxx_personality_v0
	.section	.note.GNU-stack,"",@progbits
