# System V. A compiler that sees the code of a local callee may keep a
# value in a call-clobbered register across a call that does not write it
# (GCC's -fipa-ra, on at -O1 and above). After such a call the register
# holds the caller's value, not a result of the callee.
#
#   keep_b      b reaches combine in XMM1; get writes only XMM0.
#   keep_d      d reaches scale in XMM0; count writes only EAX.
#   handed      get's result reaches scale in XMM0: get writes XMM0 on
#               every path that returns.
#   via_pointer what a callee through a pointer left in XMM0 reaches scale.
#   via_import  what the import ext left in XMM0 reaches scale.
#   unproven    maybe writes XMM0 on one path and leaves it on the other:
#               it uses the register, so what reaches scale is its result.
#   handed_only get's result reaches the variadic vlog, whose fixed double
#               parameter is in XMM0 (AL = 1 says one vector register is
#               used). vlog stores XMM1 to XMM7 into its register save area
#               when AL is not zero.
#   to_vsum     get's result is in XMM0 at a call of the variadic vsum, with
#               AL = 0; vsum reads XMM0 only in its save area.
#   join_narrow a float on both paths reaches use_double, which reads XMM0
#               as a double.
#   join_float  a float on both paths reaches use_float, which reads XMM0 as
#               a float.
	.intel_syntax noprefix
	.text
	.globl	keep_b, keep_d, handed, via_pointer, via_import, unproven
	.globl	handed_only, to_vsum, join_narrow, join_float
	.hidden	get, combine, count, scale, maybe, vlog, vsum
	.hidden	get_float, use_double, use_float

	.p2align 4
	.type	get, @function
get:
	mulsd	xmm0, qword ptr [rip + three]
	addsd	xmm0, qword ptr [rip + one]
	ret
	.size	get, .-get

	.p2align 4
	.type	combine, @function
combine:
	mulsd	xmm1, xmm0
	subsd	xmm1, xmm0
	movapd	xmm0, xmm1
	ret
	.size	combine, .-combine

	.p2align 4
	.type	count, @function
count:
	lea	eax, [rdi + 2*rdi + 3]
	ret
	.size	count, .-count

	.p2align 4
	.type	scale, @function
scale:
	mulsd	xmm0, qword ptr [rip + half]
	subsd	xmm0, qword ptr [rip + one]
	ret
	.size	scale, .-scale

	.p2align 4
	.type	maybe, @function
maybe:
	test	edi, edi
	je	1f
	movsd	xmm0, qword ptr [rip + three]
1:
	ret
	.size	maybe, .-maybe

	.p2align 4
	.type	vlog, @function
vlog:
	sub	rsp, 0x30
	test	al, al
	je	1f
	movaps	xmmword ptr [rsp - 0x48], xmm1
	movaps	xmmword ptr [rsp - 0x38], xmm2
	movaps	xmmword ptr [rsp - 0x28], xmm3
	movaps	xmmword ptr [rsp - 0x18], xmm4
	movaps	xmmword ptr [rsp - 0x8], xmm5
	movaps	xmmword ptr [rsp + 0x8], xmm6
	movaps	xmmword ptr [rsp + 0x18], xmm7
1:
	cmp	edi, 1
	jne	2f
	mulsd	xmm0, qword ptr [rsp - 0x48]
	movsd	qword ptr [rip + acc], xmm0
2:
	add	rsp, 0x30
	ret
	.size	vlog, .-vlog

	.p2align 4
	.type	vsum, @function
vsum:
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
	lea	rax, [rsp + 8]
	mov	qword ptr [rip + acc], rax
	add	rsp, 0xd8
	ret
	.size	vsum, .-vsum

	.p2align 4
	.type	get_float, @function
get_float:
	movss	xmm0, dword ptr [rdi]
	ret
	.size	get_float, .-get_float

	.p2align 4
	.type	use_double, @function
use_double:
	mulsd	xmm0, xmm0
	movsd	qword ptr [rdi], xmm0
	ret
	.size	use_double, .-use_double

	.p2align 4
	.type	use_float, @function
use_float:
	mulss	xmm0, xmm0
	movss	dword ptr [rdi], xmm0
	ret
	.size	use_float, .-use_float

	.p2align 4
	.type	keep_b, @function
keep_b:
	sub	rsp, 8
	call	get
	call	combine
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.size	keep_b, .-keep_b

	.p2align 4
	.type	keep_d, @function
keep_d:
	push	rbx
	mov	rbx, rsi
	call	count
	mov	dword ptr [rbx], eax
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	pop	rbx
	ret
	.size	keep_d, .-keep_d

	.p2align 4
	.type	handed, @function
handed:
	sub	rsp, 8
	call	get
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.size	handed, .-handed

	.p2align 4
	.type	via_pointer, @function
via_pointer:
	sub	rsp, 8
	call	qword ptr [rdi]
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.size	via_pointer, .-via_pointer

	.p2align 4
	.type	via_import, @function
via_import:
	sub	rsp, 8
	call	ext@PLT
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.size	via_import, .-via_import

	.p2align 4
	.type	unproven, @function
unproven:
	sub	rsp, 8
	call	maybe
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 8
	ret
	.size	unproven, .-unproven

	.p2align 4
	.type	handed_only, @function
handed_only:
	sub	rsp, 8
	mov	eax, 1
	call	get
	mov	edi, 1
	call	vlog
	add	rsp, 8
	ret
	.size	handed_only, .-handed_only

	.p2align 4
	.type	to_vsum, @function
to_vsum:
	sub	rsp, 8
	call	get
	xor	eax, eax
	mov	edi, 1
	mov	esi, 7
	call	vsum
	add	rsp, 8
	ret
	.size	to_vsum, .-to_vsum

	.p2align 4
	.type	join_narrow, @function
join_narrow:
	push	rbx
	mov	rbx, rdi
	test	esi, esi
	je	1f
	call	get_float
	jmp	2f
1:
	movss	xmm0, dword ptr [rdi + 4]
2:
	mov	rdi, rbx
	call	use_double
	pop	rbx
	ret
	.size	join_narrow, .-join_narrow

	.p2align 4
	.type	join_float, @function
join_float:
	push	rbx
	mov	rbx, rdi
	test	esi, esi
	je	1f
	call	get_float
	jmp	2f
1:
	movss	xmm0, dword ptr [rdi + 4]
2:
	mov	rdi, rbx
	call	use_float
	pop	rbx
	ret
	.size	join_float, .-join_float

	.section .rodata
	.p2align 3
one:	.double	1.0
three:	.double	3.0
half:	.double	0.5

	.bss
	.p2align 3
acc:	.zero	8
