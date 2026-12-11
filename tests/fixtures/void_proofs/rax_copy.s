# rax_copy.c compiled by gcc 13.3.0 (Ubuntu 24.04):
# gcc -Os -fPIC -fvisibility=hidden -fno-strict-aliasing -fno-asynchronous-unwind-tables
#     -fcf-protection=none -fno-ident -S rax_copy.c
# Kept as assembly so that build.sh needs zig only.
	.file	"rax_copy.c"
	.text
	.globl	list_unlink
	.hidden	list_unlink
	.type	list_unlink, @function
list_unlink:
	movq	8(%rdi), %rcx
	movq	%rdi, %rax
	movl	%esi, %edx
	cmpl	$-1, %esi
	jne	.L2
	movl	$4294967295, %edx
	salq	$5, %rdx
	movl	$-1, 4(%rcx,%rdx)
	movl	24(%rdi), %ecx
	movq	8(%rdi), %rsi
	addq	%rdx, %rsi
	incl	%ecx
	movl	$-1, (%rsi)
	je	.L1
	addq	8(%rdi), %rdx
	movl	$-1, (%rdx)
	ret
.L2:
	movl	%esi, %esi
	salq	$5, %rsi
	leaq	(%rcx,%rsi), %r9
	movl	4(%r9), %r8d
	cmpl	$-1, %r8d
	je	.L4
	movl	%r8d, %edi
	salq	$5, %rdi
	movl	(%rcx,%rdi), %ecx
	movl	%ecx, 4(%r9)
	movq	8(%rax), %r9
	movl	(%r9,%rdi), %ecx
	cmpl	$-1, %ecx
	je	.L5
	salq	$5, %rcx
	movl	%edx, 8(%r9,%rcx)
.L5:
	movq	8(%rax), %rcx
	movl	8(%rcx,%rsi), %r9d
	movl	%r9d, 8(%rcx,%rdi)
.L4:
	cmpl	%edx, 24(%rax)
	jne	.L6
	movl	%r8d, 24(%rax)
	ret
.L6:
	movq	8(%rax), %rax
	movl	$-1, (%rax,%rsi)
.L1:
	ret
	.size	list_unlink, .-list_unlink
	.globl	list_reset
	.hidden	list_reset
	.type	list_reset, @function
list_reset:
	xorl	%eax, %eax
	movq	%rax, (%rdi)
	movq	16(%rdi), %rax
	incl	%eax
	ret
	.size	list_reset, .-list_reset
	.globl	list_drop
	.type	list_drop, @function
list_drop:
	movq	%rdi, %r10
	call	list_unlink
	movq	%r10, %rdi
	call	list_reset
	xorl	%eax, %eax
	movq	%rax, 16(%r10)
	ret
	.size	list_drop, .-list_drop
	.section	.note.GNU-stack,"",@progbits
