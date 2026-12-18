# jump_back.s: a block two functions jump to, which jumps back into the
# middle of one of them; nothing ties it to either as a part. EDIT changes
# only the block.
	.text
	.globl	jb_one
	.type	jb_one, @function
jb_one:
	.cfi_startproc
	testl	%edi, %edi
	js	jb_rare
.Ljb_back:
	leal	1(%rdi), %eax
	ret
	.cfi_endproc
	.size	jb_one, .-jb_one

	.globl	jb_two
	.type	jb_two, @function
jb_two:
	.cfi_startproc
	testl	%esi, %esi
	js	jb_rare
	movl	%esi, %eax
	imull	%edi, %eax
	ret
	.cfi_endproc
	.size	jb_two, .-jb_two

	.type	jb_rare, @function
jb_rare:
	.cfi_startproc
.ifdef EDIT
	movl	$7, %edi
.else
	movl	$3, %edi
.endif
	jmp	.Ljb_back
	.cfi_endproc
	.size	jb_rare, .-jb_rare
	.section	.note.GNU-stack,"",@progbits
