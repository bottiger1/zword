# clang 20.1 -O2 -fPIC -fno-stack-protector -fcf-protection=none -masm=intel -S
# of the C below (an import g with no answer; clang keeps the stack aligned
# with push rax / pop rax, so RAX at the return is what that pop loads):
#
#   extern double g(int);
#   extern void fill(char *);
#   int G;
#   double k_pop(int x) { double r = g(x); G = 1; return r; }
#   double k_pop2(int x) { char b[16]; fill(b); double r = g(b[x & 15]); G = 2; return r; }
	.intel_syntax noprefix
	.text
	.globl	k_pop
	.p2align	4
	.type	k_pop,@function
k_pop:
	push	rax
	call	g@PLT
	mov	rax, qword ptr [rip + G@GOTPCREL]
	mov	dword ptr [rax], 1
	pop	rax
	ret
.Lfunc_end0:
	.size	k_pop, .Lfunc_end0-k_pop
	.globl	k_pop2
	.p2align	4
	.type	k_pop2,@function
k_pop2:
	push	rbx
	sub	rsp, 16
	mov	ebx, edi
	mov	rdi, rsp
	call	fill@PLT
	and	ebx, 15
	movsx	edi, byte ptr [rsp + rbx]
	call	g@PLT
	mov	rax, qword ptr [rip + G@GOTPCREL]
	mov	dword ptr [rax], 2
	add	rsp, 16
	pop	rbx
	ret
.Lfunc_end1:
	.size	k_pop2, .Lfunc_end1-k_pop2
	.type	G,@object
	.bss
	.globl	G
	.p2align	2, 0x0
G:
	.long	0
	.size	G, 4

	.section	".note.GNU-stack","",@progbits
