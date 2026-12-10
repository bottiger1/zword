# Microsoft x64 passes the Nth argument in the Nth integer register or in
# XMM N. Each caller below writes XMM1 just before its call while RDX still
# holds a value it made earlier (the result of a previous call, kept for
# the next step), so the call site alone does not say which of the two is
# the second argument. The callee's own code does:
#
#   put_float   reads ECX, XMM1 and R8: its second argument is a float.
#   put_word    reads ECX, RDX and R8: its second argument is an integer,
#               and the caller's XMM1 is a temporary.
#
# write_float and write_word have the same shape and call one each;
# write_indirect calls put_float through a pointer, which leaves the
# position open.
#
# write_ratio computes a quotient in XMM1 with XMM0 as the divisor and
# hands on the pointer it received in RCX: XMM0 is a temporary of the
# division, or the first argument. put_ratio reads RCX and XMM1, so it is
# the temporary.
	.intel_syntax noprefix
	.text
	.globl	main
	.p2align 4
main:
	sub	rsp, 40
	call	write_float
	call	write_word
	call	write_indirect
	call	write_ratio
	add	rsp, 40
	ret

	.p2align 4
put_tag:
	mov	qword ptr [r8], rdx
	lea	rax, [r8 + 8]
	ret

	.p2align 4
put_float:
	lea	eax, [rcx*8 + 5]
	mov	byte ptr [r8], al
	movss	dword ptr [r8 + 1], xmm1
	lea	rax, [r8 + 5]
	ret

	.p2align 4
put_word:
	lea	eax, [rcx*8 + 1]
	mov	byte ptr [r8], al
	mov	qword ptr [r8 + 1], rdx
	lea	rax, [r8 + 9]
	ret

	.p2align 4
put_ratio:
	movss	dword ptr [rcx], xmm1
	ret

	.p2align 4
write_float:
	push	rbx
	sub	rsp, 32
	mov	rbx, rcx
	test	byte ptr [rcx + 16], 1
	je	.Lfloat_body
	mov	r8, rdx
	mov	rdx, qword ptr [rcx + 24]
	mov	ecx, 1
	call	put_tag
	mov	rdx, rax
.Lfloat_body:
	movss	xmm1, dword ptr [rbx + 32]
	mov	r8, rdx
	mov	ecx, 2
	call	put_float
	add	rsp, 32
	pop	rbx
	ret

	.p2align 4
write_word:
	push	rbx
	sub	rsp, 32
	mov	rbx, rcx
	test	byte ptr [rcx + 16], 1
	je	.Lword_body
	mov	r8, rdx
	mov	rdx, qword ptr [rcx + 24]
	mov	ecx, 1
	call	put_tag
	mov	rdx, rax
.Lword_body:
	movss	xmm1, dword ptr [rbx + 32]
	mulss	xmm1, xmm1
	movss	dword ptr [rbx + 36], xmm1
	mov	r8, rdx
	mov	ecx, 2
	call	put_word
	add	rsp, 32
	pop	rbx
	ret

	.p2align 4
write_indirect:
	push	rbx
	sub	rsp, 32
	mov	rbx, rcx
	test	byte ptr [rcx + 16], 1
	je	.Lindirect_body
	mov	r8, rdx
	mov	rdx, qword ptr [rcx + 24]
	mov	ecx, 1
	call	put_tag
	mov	rdx, rax
.Lindirect_body:
	movss	xmm1, dword ptr [rbx + 32]
	mov	r8, rdx
	mov	ecx, 2
	call	qword ptr [rbx + 40]
	add	rsp, 32
	pop	rbx
	ret

	.p2align 4
write_ratio:
	sub	rsp, 40
	mov	eax, dword ptr [rcx + 16]
	mov	edx, dword ptr [rcx + 20]
	xorps	xmm1, xmm1
	cvtsi2ss	xmm1, rax
	xorps	xmm0, xmm0
	cvtsi2ss	xmm0, rdx
	divss	xmm1, xmm0
	call	put_ratio
	add	rsp, 40
	ret
