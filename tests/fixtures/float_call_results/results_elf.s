# System V returns floating-point results in XMM0 and XMM1 and passes
# floating-point arguments in XMM0 to XMM7.
#
#   pass_pair    calls get_pair, which returns two floats, and hands both
#                registers on unchanged to sum_pair, which reads both.
#   print_made   calls make, then the variadic report with one double in
#                XMM0 (AL = 1). report stores every vector argument
#                register into its register save area when AL is not
#                zero: that is no evidence it takes XMM1.
#   chain_join   reaches sum_pair from get_one on one path and from a load
#                on the other.
	.intel_syntax noprefix
	.text
	.globl	pass_pair, print_made, chain_join
	.hidden	get_pair, sum_pair, report, make, get_one

	.p2align 4
	.type	get_pair, @function
get_pair:
	movss	xmm0, dword ptr [rdi]
	movss	xmm1, dword ptr [rdi + 4]
	ret
	.size	get_pair, .-get_pair

	.p2align 4
	.type	sum_pair, @function
sum_pair:
	addss	xmm0, xmm1
	ret
	.size	sum_pair, .-sum_pair

	.p2align 4
	.type	get_one, @function
get_one:
	movss	xmm0, dword ptr [rdi]
	ret
	.size	get_one, .-get_one

	.p2align 4
	.type	report, @function
report:
	sub	rsp, 0xd8
	test	al, al
	je	1f
	movaps	xmmword ptr [rsp + 0x50], xmm0
	movaps	xmmword ptr [rsp + 0x60], xmm1
	movaps	xmmword ptr [rsp + 0x70], xmm2
	movaps	xmmword ptr [rsp + 0x80], xmm3
	movaps	xmmword ptr [rsp + 0x90], xmm4
	movaps	xmmword ptr [rsp + 0xa0], xmm5
	movaps	xmmword ptr [rsp + 0xb0], xmm6
	movaps	xmmword ptr [rsp + 0xc0], xmm7
1:
	mov	qword ptr [rsp + 8], rsi
	mov	qword ptr [rsp + 16], rdx
	mov	qword ptr [rsp + 24], rcx
	mov	qword ptr [rsp + 32], r8
	mov	qword ptr [rsp + 40], r9
	lea	rax, [rsp + 8]
	mov	qword ptr [rdi], rax
	add	rsp, 0xd8
	ret
	.size	report, .-report

	.p2align 4
	.type	make, @function
make:
	lea	rax, [rdi + 16]
	ret
	.size	make, .-make

	.p2align 4
	.type	pass_pair, @function
pass_pair:
	push	rbx
	mov	rbx, rsi
	call	get_pair
	call	sum_pair
	movss	dword ptr [rbx], xmm0
	pop	rbx
	ret
	.size	pass_pair, .-pass_pair

	.p2align 4
	.type	print_made, @function
print_made:
	push	rbx
	mov	rbx, rdi
	call	make
	mov	qword ptr [rbx + 8], rax
	mov	rdi, rbx
	cvtss2sd	xmm0, dword ptr [rbx + 4]
	mov	eax, 1
	call	report
	pop	rbx
	ret
	.size	print_made, .-print_made

	.p2align 4
	.type	chain_join, @function
chain_join:
	push	rbx
	mov	rbx, rdi
	test	esi, esi
	je	1f
	call	get_one
	jmp	2f
1:
	movss	xmm0, dword ptr [rdi + 4]
2:
	call	sum_pair
	movss	dword ptr [rbx], xmm0
	pop	rbx
	ret
	.size	chain_join, .-chain_join
