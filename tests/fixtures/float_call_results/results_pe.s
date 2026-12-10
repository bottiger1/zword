# Microsoft x64 returns a floating-point result in XMM0, and a callee
# takes a floating-point argument of position N in XMM N. Each function
# called from main below runs scale, which reads XMM0 as a number (its
# first argument is a float) and returns its product in XMM0.
#
#   chain           calls scale twice; the second call takes what the
#                   first returned, unchanged in XMM0.
#   chain_indirect  calls through a pointer after scale: nothing says the
#                   target takes XMM0.
#   chain_unread    calls count after scale; count reads only RCX.
#   chain_join      reaches the second call from scale on one path and from
#                   a load on the other: the argument is the join of both.
#   chain_loop      calls scale in a loop, each call taking what the last
#                   one returned and the first a load.
	.intel_syntax noprefix
	.text
	.globl	main
	.p2align 4
main:
	sub	rsp, 40
	call	chain
	call	chain_indirect
	call	chain_unread
	call	chain_join
	call	chain_loop
	add	rsp, 40
	ret

	.p2align 4
scale:
	mulss	xmm0, dword ptr [rdx]
	ret

	.p2align 4
count:
	mov	eax, dword ptr [rcx + 24]
	ret

	.p2align 4
chain:
	push	rbx
	sub	rsp, 32
	mov	rbx, rcx
	movss	xmm0, dword ptr [rcx]
	lea	rdx, [rcx + 8]
	call	scale
	lea	rdx, [rbx + 16]
	call	scale
	movss	dword ptr [rbx + 4], xmm0
	add	rsp, 32
	pop	rbx
	ret

	.p2align 4
chain_indirect:
	push	rbx
	sub	rsp, 32
	mov	rbx, rcx
	movss	xmm0, dword ptr [rcx]
	lea	rdx, [rcx + 8]
	call	scale
	lea	rdx, [rbx + 16]
	call	qword ptr [rbx + 32]
	add	rsp, 32
	pop	rbx
	ret

	.p2align 4
chain_unread:
	push	rbx
	sub	rsp, 32
	mov	rbx, rcx
	movss	xmm0, dword ptr [rcx]
	lea	rdx, [rcx + 8]
	call	scale
	mov	rcx, rbx
	call	count
	add	rsp, 32
	pop	rbx
	ret

	.p2align 4
chain_join:
	push	rbx
	sub	rsp, 32
	mov	rbx, rcx
	test	edx, edx
	je	1f
	movss	xmm0, dword ptr [rcx]
	lea	rdx, [rcx + 8]
	call	scale
	jmp	2f
1:
	movss	xmm0, dword ptr [rcx + 4]
2:
	lea	rdx, [rbx + 16]
	call	scale
	movss	dword ptr [rbx + 4], xmm0
	add	rsp, 32
	pop	rbx
	ret

	.p2align 4
chain_loop:
	push	rsi
	push	rbx
	sub	rsp, 40
	mov	rbx, rcx
	mov	esi, edx
	movss	xmm0, dword ptr [rcx]
1:
	lea	rdx, [rbx + 8]
	call	scale
	sub	esi, 1
	jne	1b
	movss	dword ptr [rbx + 4], xmm0
	add	rsp, 40
	pop	rbx
	pop	rsi
	ret
