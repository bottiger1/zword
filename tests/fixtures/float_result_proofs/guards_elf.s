# gcc 11.4 -O2 -fPIC -fcf-protection=none -masm=intel -S (the stack
# protector on, as Ubuntu's gcc has it by default) of this C, kept here as
# assembly so that build.sh needs only zig, with movsx of a 32-bit
# register spelled movsxd:
#   /* System V, gcc -O2 -fPIC -fcf-protection=none with the stack protector as
#      Ubuntu's gcc enables it (-fstack-protector-strong): a function with a
#      local array checks its guard before it returns, which leaves RAX set. */
#   #define LOCAL static __attribute__((noinline, noclone))
#   int G;
#   double T[64];
#   void fill(char *);
#   double ext_d(int);
#   int ext_i(int);
#   /* Touches no XMM register. */
#   LOCAL int note(int i) { G += i; return G * 5; }
#   LOCAL void lfill(char *b) { for (int i = 0; i < 16; i++) b[i] = (char)(i * G); }
#   /* A double chain past the depth limit. */
#   LOCAL double w7(int i) { return T[i & 63] * 3.0; }
#   LOCAL double w6(int i) { return w7(i + 1); }
#   LOCAL double w5(int i) { return w6(i + 2); }
#   LOCAL double w4(int i) { return w5(i + 3); }
#   LOCAL double w3(int i) { return w4(i + 4); }
#   LOCAL double w2(int i) { return w3(i + 5); }
#   LOCAL double w1(int i) { return w2(i + 6); }
#   /* Doubles from a callee, RAX set by the guard check. */
#   double k_arr(int i) { char b[16]; fill(b); return w1(b[i & 15]); }
#   double k_arr_ext(int i) { char b[16]; fill(b); return ext_d(b[i & 15]); }
#   /* An int with the same check: after a local callee that keeps XMM0, and
#      after an import that may write it. */
#   int k_int_arr(int i) { char b[16]; lfill(b); return note(b[i & 15]) * 3; }
#   int k_int_arr_ext(int i) { char b[16]; fill(b); return ext_i(b[i & 15]) * 3; }
	.intel_syntax noprefix
	.text
	.p2align 4
	.type	note, @function
note:
.LFB0:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, DWORD PTR [rax]
	mov	DWORD PTR [rax], edi
	lea	eax, [rdi+rdi*4]
	ret
	.cfi_endproc
.LFE0:
	.size	note, .-note
	.p2align 4
	.type	lfill, @function
lfill:
.LFB1:
	.cfi_startproc
	mov	rcx, QWORD PTR G@GOTPCREL[rip]
	xor	edx, edx
	.p2align 4,,10
	.p2align 3
.L4:
	movzx	eax, BYTE PTR [rcx]
	imul	eax, edx
	mov	BYTE PTR [rdi+rdx], al
	add	rdx, 1
	cmp	rdx, 16
	jne	.L4
	ret
	.cfi_endproc
.LFE1:
	.size	lfill, .-lfill
	.p2align 4
	.type	w7, @function
w7:
.LFB2:
	.cfi_startproc
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	and	edi, 63
	movsd	xmm0, QWORD PTR .LC0[rip]
	mulsd	xmm0, QWORD PTR [rax+rdi*8]
	ret
	.cfi_endproc
.LFE2:
	.size	w7, .-w7
	.p2align 4
	.type	w6, @function
w6:
.LFB3:
	.cfi_startproc
	add	edi, 1
	jmp	w7
	.cfi_endproc
.LFE3:
	.size	w6, .-w6
	.p2align 4
	.type	w5, @function
w5:
.LFB4:
	.cfi_startproc
	add	edi, 2
	jmp	w6
	.cfi_endproc
.LFE4:
	.size	w5, .-w5
	.p2align 4
	.type	w4, @function
w4:
.LFB5:
	.cfi_startproc
	add	edi, 3
	jmp	w5
	.cfi_endproc
.LFE5:
	.size	w4, .-w4
	.p2align 4
	.type	w3, @function
w3:
.LFB6:
	.cfi_startproc
	add	edi, 4
	jmp	w4
	.cfi_endproc
.LFE6:
	.size	w3, .-w3
	.p2align 4
	.type	w2, @function
w2:
.LFB7:
	.cfi_startproc
	add	edi, 5
	jmp	w3
	.cfi_endproc
.LFE7:
	.size	w2, .-w2
	.p2align 4
	.type	w1, @function
w1:
.LFB8:
	.cfi_startproc
	add	edi, 6
	jmp	w2
	.cfi_endproc
.LFE8:
	.size	w1, .-w1
	.p2align 4
	.globl	k_arr
	.type	k_arr, @function
k_arr:
.LFB9:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 32
	.cfi_def_cfa_offset 48
	mov	rax, QWORD PTR fs:40
	mov	QWORD PTR 24[rsp], rax
	xor	eax, eax
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	call	w1
	mov	rax, QWORD PTR 24[rsp]
	sub	rax, QWORD PTR fs:40
	jne	.L16
	add	rsp, 32
	.cfi_remember_state
	.cfi_def_cfa_offset 16
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
.L16:
	.cfi_restore_state
	call	__stack_chk_fail@PLT
	.cfi_endproc
.LFE9:
	.size	k_arr, .-k_arr
	.p2align 4
	.globl	k_arr_ext
	.type	k_arr_ext, @function
k_arr_ext:
.LFB10:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 32
	.cfi_def_cfa_offset 48
	mov	rax, QWORD PTR fs:40
	mov	QWORD PTR 24[rsp], rax
	xor	eax, eax
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	call	ext_d@PLT
	mov	rax, QWORD PTR 24[rsp]
	sub	rax, QWORD PTR fs:40
	jne	.L20
	add	rsp, 32
	.cfi_remember_state
	.cfi_def_cfa_offset 16
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
.L20:
	.cfi_restore_state
	call	__stack_chk_fail@PLT
	.cfi_endproc
.LFE10:
	.size	k_arr_ext, .-k_arr_ext
	.p2align 4
	.globl	k_int_arr
	.type	k_int_arr, @function
k_int_arr:
.LFB11:
	.cfi_startproc
	sub	rsp, 40
	.cfi_def_cfa_offset 48
	mov	esi, edi
	mov	rax, QWORD PTR fs:40
	mov	QWORD PTR 24[rsp], rax
	xor	eax, eax
	mov	rdi, rsp
	and	esi, 15
	call	lfill
	movsx	edi, BYTE PTR [rsp+rsi]
	call	note
	lea	eax, [rax+rax*2]
	mov	rdx, QWORD PTR 24[rsp]
	sub	rdx, QWORD PTR fs:40
	jne	.L24
	add	rsp, 40
	.cfi_remember_state
	.cfi_def_cfa_offset 8
	ret
.L24:
	.cfi_restore_state
	call	__stack_chk_fail@PLT
	.cfi_endproc
.LFE11:
	.size	k_int_arr, .-k_int_arr
	.p2align 4
	.globl	k_int_arr_ext
	.type	k_int_arr_ext, @function
k_int_arr_ext:
.LFB12:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 32
	.cfi_def_cfa_offset 48
	mov	rax, QWORD PTR fs:40
	mov	QWORD PTR 24[rsp], rax
	xor	eax, eax
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	call	ext_i@PLT
	lea	eax, [rax+rax*2]
	mov	rdx, QWORD PTR 24[rsp]
	sub	rdx, QWORD PTR fs:40
	jne	.L28
	add	rsp, 32
	.cfi_remember_state
	.cfi_def_cfa_offset 16
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
.L28:
	.cfi_restore_state
	call	__stack_chk_fail@PLT
	.cfi_endproc
.LFE12:
	.size	k_int_arr_ext, .-k_int_arr_ext
	.globl	T
	.bss
	.align 32
	.type	T, @object
	.size	T, 512
T:
	.zero	512
	.globl	G
	.align 4
	.type	G, @object
	.size	G, 4
G:
	.zero	4
	.section	.rodata.cst8,"aM",@progbits,8
	.align 8
.LC0:
	.long	0
	.long	1074266112
	.section	.note.GNU-stack,"",@progbits
