# Hand-written in the shape GCC's SLP vectorizer gives two adjacent
# pointer stores (`movq`, `movq`, `punpcklqdq`, one `movups`), as in
#
#   struct node { void *vt; void *name; long count; long pad[3];
#                 void *owner; void *tag; };
#   static char tag_table[16];
#   __attribute__((noinline)) void bump(struct node *n) { n->count++; }
#   void node_init(struct node *n, void *owner)
#       { n->owner = owner; n->tag = tag_table; bump(n); n->count = 0; }
#   double node_scale(struct node *n, void *owner, double x)
#       { n->owner = owner; n->tag = tag_table; return x * x; }
#
# bump writes no XMM register, so XMM0 at node_init's return still holds
# the joined pair it stored; node_scale overwrites it with its result.
	.intel_syntax noprefix
	.text
	.p2align 4
	.type	bump, @function
bump:
	.cfi_startproc
	add	QWORD PTR 16[rdi], 1
	ret
	.cfi_endproc
	.size	bump, .-bump
	.p2align 4
	.globl	node_init
	.type	node_init, @function
node_init:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	rbx, rdi
	lea	rax, tag_table[rip]
	movq	xmm0, rsi
	movq	xmm1, rax
	punpcklqdq	xmm0, xmm1
	movups	XMMWORD PTR 48[rdi], xmm0
	call	bump
	mov	QWORD PTR 16[rbx], 0
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
	.size	node_init, .-node_init
	.p2align 4
	.globl	node_scale
	.type	node_scale, @function
node_scale:
	.cfi_startproc
	lea	rcx, tag_table[rip]
	movq	xmm1, rsi
	movq	xmm2, rcx
	punpcklqdq	xmm1, xmm2
	movups	XMMWORD PTR 48[rdi], xmm1
	mulsd	xmm0, xmm0
	ret
	.cfi_endproc
	.size	node_scale, .-node_scale
	.local	tag_table
	.comm	tag_table,16,16
	.section	.note.GNU-stack,"",@progbits
