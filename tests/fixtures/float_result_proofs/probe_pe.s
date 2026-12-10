# Microsoft x64, the shape clang-cl and MSVC give a frame over a page:
#   double big(double d) { volatile char buf[8192]; buf[0] = 3; return scale(d, (char *)buf) + 1.0; }
# __chkstk is imported (ntdll.dll exports it) through a jmp [IAT] stub. It
# keeps every register but R10 and R11 wherever it is linked from: d
# reaches scale in XMM0. big_slot calls it through its IAT slot instead.
# Assembled by build.sh.
	.intel_syntax noprefix
	.text
	.globl	big, main
	.p2align 4
scale:
	movsx	eax, byte ptr [rdx + 100]
	cvtsi2sd	xmm1, eax
	mulsd	xmm0, xmm1
	ret
	.p2align 4
big:
	mov	eax, 0x2028
	call	__chkstk
	sub	rsp, rax
	xor	eax, eax
	mov	byte ptr [rsp + rax + 0x20], 3
	lea	rdx, [rsp + 0x20]
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x2028
	ret
# The same, calling __chkstk through its import slot.
	.globl	big_slot
	.p2align 4
big_slot:
	mov	eax, 0x2028
	call	qword ptr [rip + __imp___chkstk]
	sub	rsp, rax
	xor	eax, eax
	mov	byte ptr [rsp + rax + 0x20], 3
	lea	rdx, [rsp + 0x20]
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x2028
	ret
	.p2align 4
main:
	xor	eax, eax
	ret
	.section .rdata,"dr"
	.p2align 3
one:	.double 1.0
