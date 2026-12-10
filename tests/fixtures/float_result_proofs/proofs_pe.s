# Microsoft x64. A stack probe keeps every register but R10 and R11 and
# the compilers that call it rely on that (MSVC and clang-cl call
# __chkstk in the prologue of a frame over a page). GCC's -fipa-ra keeps
# values in call-clobbered registers across a local callee that does not
# write them, for this target as for System V.
#
#   big          d reaches scale_buf in XMM0 across the probe.
#   keep_d       d reaches scale in XMM0; count writes only EAX.
#   handed       get's result reaches scale in XMM0.
#   via_pointer  what a callee through a pointer left in XMM0 reaches scale.
#   via_import   what GetTickCount, an import reached through its stub,
#                left in XMM0 reaches scale.
#   unproven     maybe writes XMM0 on one path and leaves it on the other:
#                it uses the register, so what reaches scale is its result.
#   pass_on      its own second parameter, a double in XMM1, goes on to mix
#                in the same position; RDX is never written.
#   both_made    makes a value in EAX and loads one into XMM0, both only
#                for the return.
#   mixed_return returns a double constant on one path, and on the other a
#                double it also stores.
#   kept_return  hands a double to keeper in XMM0; keeper reads it, writes
#                EAX and leaves XMM0: the double or keeper's result may be
#                the result.
#   held_return  loads a double into XMM0 and calls count, which neither
#                reads nor writes XMM0.
#   user         reads what kept_return and held_return leave in RAX and
#                XMM0.
#   unrecorded   wrapper calls count; neither uses XMM0, so the parameter
#                reaches scale across both.
#   made_after   maker calls count and then writes XMM0: what reaches scale
#                is maker's result.
#   conv_after   conv writes XMM0 with an integer to float conversion:
#                what reaches scale is conv's result.
#   opaque_after restore runs FXRSTOR, which may write XMM0 or not: what
#                reaches scale is not known.
	.intel_syntax noprefix
	.text
	.globl	main

	.p2align 4
main:
	sub	rsp, 40
	call	big
	call	keep_d
	call	handed
	call	via_pointer
	call	via_import
	call	unproven
	call	pass_on
	call	both_made
	call	mixed_return
	call	user
	xor	eax, eax
	add	rsp, 40
	ret

	.p2align 4
probe:
	sub	rsp, 0x10
	mov	qword ptr [rsp], r10
	mov	qword ptr [rsp + 8], r11
	xor	r11, r11
	lea	r10, [rsp + 0x18]
	sub	r10, rax
	cmovb	r10, r11
	mov	r11, qword ptr gs:[0x10]
	cmp	r10, r11
	jae	2f
	and	r10w, 0xf000
1:
	lea	r11, [r11 - 0x1000]
	mov	byte ptr [r11], 0
	cmp	r10, r11
	jne	1b
2:
	mov	r10, qword ptr [rsp]
	mov	r11, qword ptr [rsp + 8]
	add	rsp, 0x10
	ret

	.p2align 4
get:
	mulsd	xmm0, qword ptr [rip + three]
	addsd	xmm0, qword ptr [rip + one]
	ret

	.p2align 4
count:
	lea	eax, [rcx + 2*rcx + 3]
	ret

	.p2align 4
scale:
	mulsd	xmm0, qword ptr [rip + half]
	subsd	xmm0, qword ptr [rip + one]
	ret

	.p2align 4
scale_buf:
	movsx	eax, byte ptr [rdx + 100]
	cvtsi2sd	xmm1, eax
	mulsd	xmm0, xmm1
	ret

	.p2align 4
maybe:
	test	ecx, ecx
	je	1f
	movsd	xmm0, qword ptr [rip + three]
1:
	ret

	.p2align 4
big:
	mov	eax, 0x2028
	call	probe
	sub	rsp, rax
	movsxd	rdx, edx
	mov	byte ptr [rsp + rdx + 0x20], 3
	lea	rdx, [rsp + 0x20]
	call	scale_buf
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x2028
	ret

	.p2align 4
keep_d:
	push	rbx
	sub	rsp, 0x20
	mov	rbx, r8
	mov	ecx, edx
	call	count
	mov	dword ptr [rbx], eax
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x20
	pop	rbx
	ret

	.p2align 4
handed:
	sub	rsp, 0x28
	call	get
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
via_pointer:
	sub	rsp, 0x28
	call	qword ptr [rcx]
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
via_import:
	sub	rsp, 0x28
	call	GetTickCount
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
unproven:
	sub	rsp, 0x28
	call	maybe
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
mix:
	cvtsi2sd	xmm0, ecx
	mulsd	xmm0, xmm1
	cvtsi2sd	xmm1, r8
	addsd	xmm0, xmm1
	cvtss2sd	xmm3, xmm3
	subsd	xmm0, xmm3
	ret

	.p2align 4
pass_on:
	sub	rsp, 0x28
	movsxd	r8, ecx
	lea	r8, [r8 + 2*r8]
	cvtsd2ss	xmm3, xmm1
	call	mix
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
both_made:
	movsd	xmm0, qword ptr [rsp + 0x28]
	movzx	eax, r8b
	add	eax, 1
	ret

	.p2align 4
mixed_return:
	test	ecx, ecx
	je	1f
	movsd	xmm0, qword ptr [rip + three]
	ret
1:
	cvtsi2sd	xmm0, edx
	mulsd	xmm0, qword ptr [rip + half]
	movsd	qword ptr [rip + stored], xmm0
	ret

	.p2align 4
keeper:
	movsd	qword ptr [rip + stored], xmm0
	mov	eax, 1
	ret

	.p2align 4
kept_return:
	sub	rsp, 0x28
	movsd	xmm0, qword ptr [rcx]
	call	keeper
	add	rsp, 0x28
	ret

	.p2align 4
held_return:
	sub	rsp, 0x28
	movsd	xmm0, qword ptr [rcx]
	call	count
	add	rsp, 0x28
	ret

	.p2align 4
user:
	push	rbx
	sub	rsp, 0x20
	mov	rbx, rcx
	call	kept_return
	mov	qword ptr [rip + stored], rax
	movsd	qword ptr [rip + stored], xmm0
	mov	rcx, rbx
	call	held_return
	mov	qword ptr [rip + stored], rax
	movsd	qword ptr [rip + stored], xmm0
	call	unrecorded
	call	made_after
	call	conv_after
	call	opaque_after
	add	rsp, 0x20
	pop	rbx
	ret

	.p2align 4
wrapper:
	sub	rsp, 0x28
	call	count
	add	rsp, 0x28
	ret

	.p2align 4
unrecorded:
	sub	rsp, 0x28
	call	wrapper
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
maker:
	sub	rsp, 0x28
	call	count
	cvtsi2sd	xmm0, eax
	add	rsp, 0x28
	ret

	.p2align 4
made_after:
	sub	rsp, 0x28
	call	maker
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
conv:
	movd	xmm0, ecx
	cvtdq2ps	xmm0, xmm0
	ret

	.p2align 4
conv_after:
	sub	rsp, 0x28
	call	conv
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.p2align 4
restore:
	fxrstor	[rcx]
	ret

	.p2align 4
opaque_after:
	sub	rsp, 0x28
	call	restore
	call	scale
	addsd	xmm0, qword ptr [rip + one]
	add	rsp, 0x28
	ret

	.section .rdata, "dr"
	.p2align 3
one:	.double	1.0
three:	.double	3.0
half:	.double	0.5

	.data
	.p2align 3
stored:	.double	0.0
