# Microsoft x64: d (XMM0) reaches scale across a local callee. The callee
# calls or jumps to the imported stack probe through its import slot
# (ntdll.dll's __chkstk keeps every register but R10 and R11), or calls or
# jumps to another import (Tick, of other.dll) through its slot, which
# leaves the convention's registers. Assembled by build.sh with import
# libraries from probe_ntdll.def and slots_other.def.
	.intel_syntax noprefix
	.text
	.globl	k_slot_only, k_slot_fixed, k_probe_slot, k_probe_jmp, k_other_slot, k_other_jmp, main
	.p2align 4
scale:
	cvtsi2sd	xmm1, edx
	mulsd	xmm0, xmm1
	ret
	.p2align 4
c_probe_slot:
	mov	eax, 0x2028
	call	qword ptr [rip + __imp___chkstk]
	sub	rsp, rax
	mov	byte ptr [rsp + 0x20], 3
	movzx	eax, byte ptr [rsp + 0x20]
	add	rsp, 0x2028
	ret
	.p2align 4
c_probe_jmp:
	mov	eax, 0x1000
	jmp	qword ptr [rip + __imp___chkstk]
	.p2align 4
c_slot_only:
	mov	eax, 0x100
	call	qword ptr [rip + __imp___chkstk]
	ret
	.p2align 4
c_slot_fixed:
	mov	eax, 0x2028
	call	qword ptr [rip + __imp___chkstk]
	sub	rsp, 0x2028
	mov	byte ptr [rsp + 0x20], 3
	movzx	eax, byte ptr [rsp + 0x20]
	add	rsp, 0x2028
	ret
	.p2align 4
c_other_slot:
	sub	rsp, 0x28
	call	qword ptr [rip + __imp_Tick]
	add	rsp, 0x28
	ret
	.p2align 4
c_other_jmp:
	jmp	qword ptr [rip + __imp_Tick]
	.macro K name, callee
	.p2align 4
\name:
	sub	rsp, 0x28
	call	\callee
	mov	edx, eax
	call	scale
	add	rsp, 0x28
	ret
	.endm
	K k_probe_slot, c_probe_slot
	K k_probe_jmp, c_probe_jmp
	K k_other_slot, c_other_slot
	K k_slot_only, c_slot_only
	K k_slot_fixed, c_slot_fixed
	K k_other_jmp, c_other_jmp
	.p2align 4
main:
	xor	eax, eax
	ret
