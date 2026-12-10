# System V shapes of what a callee leaves in XMM0 that need more than the
# callee's ordinary returns (see README.md). Assembled by build.sh.
	.intel_syntax noprefix
	.text

	.p2align 4
use_d:
	.cfi_startproc
	mulsd	xmm0, xmm0
	ret
	.cfi_endproc

# A retpoline: `jmp rax` made a call to the thunk, whose `ret` goes to
# what it stored over its return address.
	.p2align 4
thunk_rax:
	.cfi_startproc
	call	2f
1:	pause
	lfence
	jmp	1b
2:	mov	qword ptr [rsp], rax
	ret
	.cfi_endproc

	.p2align 4
dispatch_thunk:
	.cfi_startproc
	test	rdi, rdi
	je	1f
	mov	rax, rdi
	jmp	thunk_rax
1:	ret
	.cfi_endproc

	.p2align 4
	.globl	k_thunk
k_thunk:
	.cfi_startproc
	sub	rsp, 8
	call	dispatch_thunk
	call	use_d
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.cfi_endproc

# The same thunk inline.
	.p2align 4
dispatch_inline:
	.cfi_startproc
	test	rdi, rdi
	je	3f
	call	2f
1:	pause
	lfence
	jmp	1b
2:	mov	qword ptr [rsp], rdi
	ret
3:	ret
	.cfi_endproc

	.p2align 4
	.globl	k_inline
k_inline:
	.cfi_startproc
	sub	rsp, 8
	call	dispatch_inline
	call	use_d
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.cfi_endproc

# `push rdi; ret`: a jump through rdi.
	.p2align 4
dispatch_push:
	.cfi_startproc
	test	rdi, rdi
	je	1f
	push	rdi
	ret
1:	ret
	.cfi_endproc

	.p2align 4
	.globl	k_push
k_push:
	.cfi_startproc
	sub	rsp, 8
	call	dispatch_push
	call	use_d
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.cfi_endproc

# Counter-case: a store next to the return address, not over it.
	.p2align 4
store_next:
	.cfi_startproc
	mov	qword ptr [rsp + 8], rdi
	ret
	.cfi_endproc

	.p2align 4
	.globl	k_store_next
k_store_next:
	.cfi_startproc
	sub	rsp, 8
	call	store_next
	call	use_d
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.cfi_endproc

# GCC -fipa-ra keeps b and c in XMM1 and XMM2 across get, which writes
# only XMM0; comb3 reads all three.
	.p2align 4
get:
	.cfi_startproc
	mulsd	xmm0, qword ptr [rip + three]
	ret
	.cfi_endproc

	.p2align 4
comb3:
	.cfi_startproc
	mulsd	xmm0, xmm1
	subsd	xmm0, xmm2
	ret
	.cfi_endproc

	.p2align 4
comb2:
	.cfi_startproc
	mulsd	xmm0, xmm1
	ret
	.cfi_endproc

	.p2align 4
	.globl	k_three
k_three:
	.cfi_startproc
	sub	rsp, 8
	call	get
	call	comb3
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.cfi_endproc

# Counter-case: comb2 reads only XMM0 and XMM1.
	.p2align 4
	.globl	k_two
k_two:
	.cfi_startproc
	sub	rsp, 8
	call	get
	call	comb2
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.cfi_endproc

# opaque restores the vector state: what XMM0 holds after it is not known.
	.p2align 4
opaque:
	.cfi_startproc
	fxrstor	[rdi]
	ret
	.cfi_endproc

	.p2align 4
	.globl	k_unknown_ret
k_unknown_ret:
	.cfi_startproc
	push	rbx
	call	opaque
	pop	rbx
	ret
	.cfi_endproc

# Counter-case: EAX made for the return.
	.p2align 4
	.globl	k_made_ret
k_made_ret:
	.cfi_startproc
	push	rbx
	call	opaque
	mov	eax, 1
	pop	rbx
	ret
	.cfi_endproc

	.section .rodata
	.p2align 3
one:	.double 1.0
three:	.double 3.0
