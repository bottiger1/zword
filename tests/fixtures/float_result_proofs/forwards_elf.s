# System V returns that hand on a call's whole result, and returns that
# do not (see README.md). Assembled by build.sh.
	.intel_syntax noprefix
	.text

# opaque restores the vector state: what XMM0 holds after it is not known.
	.p2align 4
opaque:
	.cfi_startproc
	xrstor	[rdi]
	ret
	.cfi_endproc

# An integer chain seven calls deep that touches no XMM register, and a
# chain as deep whose last function writes only XMM0.
	.p2align 4
i7:
	.cfi_startproc
	lea	eax, [rdi + 2*rdi]
	ret
	.cfi_endproc

	.macro LINK name, next, add
	.p2align 4
\name:
	.cfi_startproc
	push	rbx
	call	\next
	pop	rbx
	add	eax, \add
	ret
	.cfi_endproc
	.endm

	LINK	i6, i7, 1
	LINK	i5, i6, 2
	LINK	i4, i5, 3
	LINK	i3, i4, 4
	LINK	i2, i3, 5
	LINK	i1, i2, 6

	.p2align 4
w7:
	.cfi_startproc
	movsd	xmm0, qword ptr [rip + two]
	ret
	.cfi_endproc

	.macro PASS name, next
	.p2align 4
\name:
	.cfi_startproc
	push	rbx
	call	\next
	pop	rbx
	ret
	.cfi_endproc
	.endm

	PASS	w6, w7
	PASS	w5, w6
	PASS	w4, w5
	PASS	w3, w4
	PASS	w2, w3
	PASS	w1, w2

	.globl	k_ptr_tail, k_two, k_int_dbl, k_dbl_rdx, k_ptr_rdx
	.globl	k_ptr_kept, k_mixed

# A tail jump through a pointer.
	.p2align 4
k_ptr_tail:
	.cfi_startproc
	jmp	qword ptr [rdi + 0x10]
	.cfi_endproc

# Two tail jumps, each to a callee whose result is not known.
	.p2align 4
k_two:
	.cfi_startproc
	test	edi, edi
	je	1f
	jmp	w1
1:	jmp	opaque
	.cfi_endproc

# Two tail jumps, to an integer chain and to a callee whose result is not
# known.
	.p2align 4
k_int_dbl:
	.cfi_startproc
	test	edi, edi
	je	1f
	jmp	i1
1:	jmp	w1
	.cfi_endproc

# EDX written after the call: not the callee's whole result.
	.p2align 4
k_dbl_rdx:
	.cfi_startproc
	push	rbx
	call	w1
	xor	edx, edx
	pop	rbx
	ret
	.cfi_endproc

	.p2align 4
k_ptr_rdx:
	.cfi_startproc
	push	rbx
	mov	rax, rdi
	mov	rdi, rsi
	call	rax
	xor	edx, edx
	pop	rbx
	ret
	.cfi_endproc

# RAX also stored: the text names the result before the return.
	.p2align 4
k_ptr_kept:
	.cfi_startproc
	push	rbx
	mov	rbx, rsi
	call	rdi
	mov	qword ptr [rbx], rax
	pop	rbx
	ret
	.cfi_endproc

# One return hands on w1's result, the other makes EAX.
	.p2align 4
k_mixed:
	.cfi_startproc
	test	edi, edi
	je	1f
	push	rbx
	call	w1
	pop	rbx
	ret
1:	mov	eax, 5
	ret
	.cfi_endproc

	.section .rodata
	.p2align 3
two:	.double 2.0
