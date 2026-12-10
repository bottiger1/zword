# System V shapes of what a function's return hands on (see README.md).
# Assembled by build.sh.
	.intel_syntax noprefix
	.text

	.p2align 4
use_d:
	.cfi_startproc
	mulsd	xmm0, xmm0
	ret
	.cfi_endproc

	.p2align 4
get:
	.cfi_startproc
	movsd	xmm0, qword ptr [rip + two]
	ret
	.cfi_endproc

# Returns through a return address the function overwrote: through an
# alias of the stack pointer, from an earlier block than the return, or
# from below it after moving the stack pointer. Each goes to get.
	.p2align 4
r_alias:
	.cfi_startproc
	lea	rax, [rip + get]
	mov	rcx, rsp
	mov	qword ptr [rcx], rax
	ret
	.cfi_endproc

	.p2align 4
r_earlier:
	.cfi_startproc
	lea	rax, [rip + get]
	mov	qword ptr [rsp], rax
	test	edi, edi
	jne	1f
	ret
1:	ret
	.cfi_endproc

	.p2align 4
r_below:
	.cfi_startproc
	lea	rax, [rip + get]
	mov	qword ptr [rsp - 8], rax
	sub	rsp, 8
	ret
	.cfi_endproc

# Stores next to the return address, which they leave alone: the
# caller's home space and the red zone.
	.p2align 4
n_home:
	.cfi_startproc
	mov	qword ptr [rsp + 8], rdi
	ret
	.cfi_endproc

	.p2align 4
n_red:
	.cfi_startproc
	mov	qword ptr [rsp - 8], rdi
	ret
	.cfi_endproc

	.macro CALLER name, callee
	.p2align 4
	.globl	\name
\name:
	.cfi_startproc
	sub	rsp, 8
	call	\callee
	call	use_d
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.cfi_endproc
	.endm

	CALLER	k_alias, r_alias
	CALLER	k_earlier, r_earlier
	CALLER	k_below, r_below
	CALLER	k_home, n_home
	CALLER	k_red, n_red

# opaque restores the vector state: what XMM0 holds after it is not known.
	.p2align 4
opaque:
	.cfi_startproc
	xrstor	[rdi]
	ret
	.cfi_endproc

# The same, but it makes EAX on its return.
	.p2align 4
opaque_int:
	.cfi_startproc
	xrstor	[rdi]
	mov	eax, 1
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

# return f(...): after a call, in tail position, and through a pointer.
	.globl	k_int_ret, k_int_tail, k_dbl_ret, k_dbl_tail
	.globl	k_opaque_tail, k_opaque_int, k_ptr_ret
	PASS	k_int_ret, i1
	PASS	k_dbl_ret, w1
	PASS	k_opaque_int, opaque_int

	.p2align 4
k_int_tail:
	.cfi_startproc
	jmp	i1
	.cfi_endproc

	.p2align 4
k_dbl_tail:
	.cfi_startproc
	jmp	w1
	.cfi_endproc

	.p2align 4
k_opaque_tail:
	.cfi_startproc
	jmp	opaque
	.cfi_endproc

	.p2align 4
k_ptr_ret:
	.cfi_startproc
	push	rbx
	mov	rax, rdi
	mov	rdi, rsi
	call	rax
	pop	rbx
	ret
	.cfi_endproc

	.section .rodata
	.p2align 3
one:	.double 1.0
two:	.double 2.0
