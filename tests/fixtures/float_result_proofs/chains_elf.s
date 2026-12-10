# gcc 11.4 -O2 -fPIC -fcf-protection=none -fno-stack-protector -masm=intel
# -S of this C (kept here as assembly so that build.sh needs only zig),
# with movsx of a 32-bit register spelled movsxd, and the hand-written
# code at the end:
#   /* System V, gcc -O2 -fPIC -fcf-protection=none (-fipa-ra is on at -O2). */
#   #define LOCAL static __attribute__((noinline, noclone))
#   #define THUNK __attribute__((function_return("thunk")))
#   int G;
#   double T[64];
#   void fill(char *);
#   /* An int function that touches no XMM register. */
#   LOCAL int note(int i) { G += i; return G * 5; }
#   /* A double chain: only w7 writes XMM0. */
#   LOCAL double w7(int i) { return T[i & 63] * 3.0; }
#   LOCAL double w6(int i) { return w7(i + 1); }
#   LOCAL double w5(int i) { return w6(i + 2); }
#   LOCAL double w4(int i) { return w5(i + 3); }
#   LOCAL double w3(int i) { return w4(i + 4); }
#   LOCAL double w2(int i) { return w3(i + 5); }
#   LOCAL double w1(int i) { return w2(i + 6); }
#   /* The double stays in XMM0 across note; RAX holds note's result. */
#   LOCAL double h1(int i) { double v = w1(i); note(i); return v; }
#   LOCAL double h3(int i) { double v = w3(i); note(i); return v; }
#   double k_h1(int i) { char b[16]; fill(b); return h1(b[i & 15]); }
#   double k_h1_tail(int i) { return h1(i); }
#   double k_h3(int i) { char b[16]; fill(b); return h3(b[i & 15]); }
#   /* RAX written after the last call. */
#   LOCAL double h_after(int i) { double v = w1(i); G = i + 1; return v; }
#   double k_h_after(int i) { char b[16]; fill(b); return h_after(b[i & 15]); }
#   /* An integer chain of tail jumps to a maker. */
#   LOCAL int i8(int x) { return x * 7 + 1; }
#   LOCAL int i7(int x) { G++; return i8(x + 1); }
#   LOCAL int i6(int x) { G++; return i7(x + 1); }
#   LOCAL int i5(int x) { G++; return i6(x + 1); }
#   LOCAL int i4(int x) { G++; return i5(x + 1); }
#   LOCAL int i3(int x) { G++; return i4(x + 1); }
#   LOCAL int i2(int x) { G++; return i3(x + 1); }
#   LOCAL int i1(int x) { G++; return i2(x + 1); }
#   int k_i1(int x) { char b[16]; fill(b); return i1(b[x & 15]); }
#   int k_i3_tail(int x) { return i3(x); }
#   /* XMM0 made before count and kept across it; RAX is count's result. */
#   LOCAL int count(int x) { G += x; return x * 7 + 3; }
#   LOCAL double made_kept(int x, const double *p) { double d = *p * 2.0; G = count(x); return d; }
#   double k_made(int x, const double *p) { char b[16]; fill(b); return made_kept(b[x & 15], p); }
#   /* Tail calls that hand on the caller's own double parameter. */
#   LOCAL double sink(double d, int x) { return d * x; }
#   LOCAL int plain(int n) { G += n; return G * 3; }
#   double t_direct(double d, int n) { return sink(d, n * 2); }
#   double t_after_keeper(double d, int n) { int r = plain(n); return sink(d, r); }
#   double t_after_keeper_nontail(double d, int n) { int r = plain(n); return sink(d, r) + 1.0; }
#   /* Callees with a realigned frame and with a variable-length array. */
#   LOCAL int drap(int n) {
#     int big[n];
#     int al[16] __attribute__((aligned(64)));
#     for (int i = 0; i < n; i++) big[i] = i * G;
#     for (int i = 0; i < 16; i++) al[i] = big[i % n] + i;
#     asm volatile("" : : "r"(al), "r"(big) : "memory");
#     return al[n & 15];
#   }
#   LOCAL int vla(int n) {
#     int big[n];
#     for (int i = 0; i < n; i++) big[i] = i * G;
#     asm volatile("" : : "r"(big) : "memory");
#     return big[n / 2];
#   }
#   double k_drap(double d, int n) { int r = drap(n); return sink(d, r); }
#   double k_vla(double d, int n) { int r = vla(n); return sink(d, r); }
#   double k_vla2(double d, int n) { int r = vla(n); return sink(d, r) + 1.0; }
#   /* Every return a jump to the return thunk. */
#   LOCAL THUNK int r_count(int x) { return x * 7 + 3; }
#   LOCAL THUNK double r_use(double x) { return x * x; }
#   THUNK double k_keep2(double d, int x) { G = r_count(x); return r_use(d) + 1.0; }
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
	.type	w7, @function
w7:
.LFB1:
	.cfi_startproc
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	and	edi, 63
	movsd	xmm0, QWORD PTR .LC0[rip]
	mulsd	xmm0, QWORD PTR [rax+rdi*8]
	ret
	.cfi_endproc
.LFE1:
	.size	w7, .-w7
	.p2align 4
	.type	w6, @function
w6:
.LFB2:
	.cfi_startproc
	add	edi, 1
	jmp	w7
	.cfi_endproc
.LFE2:
	.size	w6, .-w6
	.p2align 4
	.type	w5, @function
w5:
.LFB3:
	.cfi_startproc
	add	edi, 2
	jmp	w6
	.cfi_endproc
.LFE3:
	.size	w5, .-w5
	.p2align 4
	.type	w4, @function
w4:
.LFB4:
	.cfi_startproc
	add	edi, 3
	jmp	w5
	.cfi_endproc
.LFE4:
	.size	w4, .-w4
	.p2align 4
	.type	w3, @function
w3:
.LFB5:
	.cfi_startproc
	add	edi, 4
	jmp	w4
	.cfi_endproc
.LFE5:
	.size	w3, .-w3
	.p2align 4
	.type	w2, @function
w2:
.LFB6:
	.cfi_startproc
	add	edi, 5
	jmp	w3
	.cfi_endproc
.LFE6:
	.size	w2, .-w2
	.p2align 4
	.type	w1, @function
w1:
.LFB7:
	.cfi_startproc
	add	edi, 6
	jmp	w2
	.cfi_endproc
.LFE7:
	.size	w1, .-w1
	.p2align 4
	.type	h1, @function
h1:
.LFB8:
	.cfi_startproc
	mov	r8d, edi
	call	w1
	mov	edi, r8d
	call	note
	ret
	.cfi_endproc
.LFE8:
	.size	h1, .-h1
	.p2align 4
	.type	h3, @function
h3:
.LFB9:
	.cfi_startproc
	mov	r8d, edi
	call	w3
	mov	edi, r8d
	call	note
	ret
	.cfi_endproc
.LFE9:
	.size	h3, .-h3
	.p2align 4
	.type	h_after, @function
h_after:
.LFB13:
	.cfi_startproc
	mov	edx, edi
	call	w1
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edx, 1
	mov	DWORD PTR [rax], edx
	ret
	.cfi_endproc
.LFE13:
	.size	h_after, .-h_after
	.p2align 4
	.type	i8, @function
i8:
.LFB15:
	.cfi_startproc
	lea	eax, 0[0+rdi*8]
	sub	eax, edi
	add	eax, 1
	ret
	.cfi_endproc
.LFE15:
	.size	i8, .-i8
	.p2align 4
	.type	i7, @function
i7:
.LFB16:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, 1
	add	DWORD PTR [rax], 1
	jmp	i8
	.cfi_endproc
.LFE16:
	.size	i7, .-i7
	.p2align 4
	.type	i6, @function
i6:
.LFB17:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, 1
	add	DWORD PTR [rax], 1
	jmp	i7
	.cfi_endproc
.LFE17:
	.size	i6, .-i6
	.p2align 4
	.type	i5, @function
i5:
.LFB18:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, 1
	add	DWORD PTR [rax], 1
	jmp	i6
	.cfi_endproc
.LFE18:
	.size	i5, .-i5
	.p2align 4
	.type	i4, @function
i4:
.LFB19:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, 1
	add	DWORD PTR [rax], 1
	jmp	i5
	.cfi_endproc
.LFE19:
	.size	i4, .-i4
	.p2align 4
	.type	i3, @function
i3:
.LFB20:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, 1
	add	DWORD PTR [rax], 1
	jmp	i4
	.cfi_endproc
.LFE20:
	.size	i3, .-i3
	.p2align 4
	.type	i2, @function
i2:
.LFB21:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, 1
	add	DWORD PTR [rax], 1
	jmp	i3
	.cfi_endproc
.LFE21:
	.size	i2, .-i2
	.p2align 4
	.type	i1, @function
i1:
.LFB22:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, 1
	add	DWORD PTR [rax], 1
	jmp	i2
	.cfi_endproc
.LFE22:
	.size	i1, .-i1
	.p2align 4
	.type	count, @function
count:
.LFB25:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	DWORD PTR [rax], edi
	lea	eax, 0[0+rdi*8]
	sub	eax, edi
	add	eax, 3
	ret
	.cfi_endproc
.LFE25:
	.size	count, .-count
	.p2align 4
	.type	made_kept, @function
made_kept:
.LFB26:
	.cfi_startproc
	movsd	xmm0, QWORD PTR [rsi]
	call	count
	mov	rdx, QWORD PTR G@GOTPCREL[rip]
	addsd	xmm0, xmm0
	mov	DWORD PTR [rdx], eax
	ret
	.cfi_endproc
.LFE26:
	.size	made_kept, .-made_kept
	.p2align 4
	.type	sink, @function
sink:
.LFB28:
	.cfi_startproc
	movapd	xmm1, xmm0
	pxor	xmm0, xmm0
	cvtsi2sd	xmm0, edi
	mulsd	xmm0, xmm1
	ret
	.cfi_endproc
.LFE28:
	.size	sink, .-sink
	.p2align 4
	.type	plain, @function
plain:
.LFB29:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, DWORD PTR [rax]
	mov	DWORD PTR [rax], edi
	lea	eax, [rdi+rdi*2]
	ret
	.cfi_endproc
.LFE29:
	.size	plain, .-plain
	.p2align 4
	.type	r_count, @function
r_count:
.LFB38:
	.cfi_startproc
	lea	eax, 0[0+rdi*8]
	sub	eax, edi
	add	eax, 3
	jmp	__x86_return_thunk
	.cfi_endproc
.LFE38:
	.size	r_count, .-r_count
	.p2align 4
	.type	r_use, @function
r_use:
.LFB39:
	.cfi_startproc
	mulsd	xmm0, xmm0
	jmp	__x86_return_thunk
	.cfi_endproc
.LFE39:
	.size	r_use, .-r_use
	.p2align 4
	.type	drap, @function
drap:
.LFB33:
	.cfi_startproc
	lea	r10, 8[rsp]
	.cfi_def_cfa 10, 0
	and	rsp, -64
	movsxd	rax, edi
	push	QWORD PTR -8[r10]
	mov	rsi, rax
	lea	rax, 15[0+rax*4]
	push	rbp
	mov	rdx, rax
	and	rax, -4096
	and	rdx, -16
	mov	rbp, rsp
	.cfi_escape 0x10,0x6,0x2,0x76,0
	push	r10
	.cfi_escape 0xf,0x3,0x76,0x78,0x6
	sub	rsp, 104
	mov	rcx, rsp
	sub	rcx, rax
	cmp	rsp, rcx
	je	.L29
.L40:
	sub	rsp, 4096
	or	QWORD PTR 4088[rsp], 0
	cmp	rsp, rcx
	jne	.L40
.L29:
	and	edx, 4095
	sub	rsp, rdx
	test	rdx, rdx
	jne	.L41
.L30:
	mov	rdi, rsp
	test	esi, esi
	jle	.L31
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	mov	edx, esi
	lea	rcx, [rdi+rdx*4]
	xor	edx, edx
	mov	r8d, DWORD PTR [rax]
	mov	rax, rdi
	.p2align 4,,10
	.p2align 3
.L32:
	mov	DWORD PTR [rax], edx
	add	rax, 4
	add	edx, r8d
	cmp	rax, rcx
	jne	.L32
.L31:
	xor	ecx, ecx
	lea	r8, -112[rbp]
	.p2align 4,,10
	.p2align 3
.L33:
	mov	eax, ecx
	cdq
	idiv	esi
	movsxd	rdx, edx
	mov	eax, DWORD PTR [rdi+rdx*4]
	add	eax, ecx
	mov	DWORD PTR [r8+rcx*4], eax
	add	rcx, 1
	cmp	rcx, 16
	jne	.L33
	mov	r10, QWORD PTR -8[rbp]
	.cfi_remember_state
	.cfi_def_cfa 10, 0
	and	esi, 15
	mov	eax, DWORD PTR -112[rbp+rsi*4]
	leave
	lea	rsp, -8[r10]
	.cfi_def_cfa 7, 8
	ret
.L41:
	.cfi_restore_state
	or	QWORD PTR -8[rsp+rdx], 0
	jmp	.L30
	.cfi_endproc
.LFE33:
	.size	drap, .-drap
	.p2align 4
	.type	vla, @function
vla:
.LFB34:
	.cfi_startproc
	push	rbp
	.cfi_def_cfa_offset 16
	.cfi_offset 6, -16
	movsxd	rax, edi
	lea	rax, 15[0+rax*4]
	mov	rdx, rax
	and	rax, -4096
	mov	rcx, rsp
	mov	rbp, rsp
	.cfi_def_cfa_register 6
	and	rdx, -16
	sub	rcx, rax
	cmp	rsp, rcx
	je	.L44
.L53:
	sub	rsp, 4096
	or	QWORD PTR 4088[rsp], 0
	cmp	rsp, rcx
	jne	.L53
.L44:
	and	edx, 4095
	sub	rsp, rdx
	test	rdx, rdx
	jne	.L54
.L45:
	mov	r8, rsp
	test	edi, edi
	jle	.L46
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	mov	edx, edi
	lea	rcx, [r8+rdx*4]
	xor	edx, edx
	mov	esi, DWORD PTR [rax]
	mov	rax, r8
	.p2align 4,,10
	.p2align 3
.L47:
	mov	DWORD PTR [rax], edx
	add	rax, 4
	add	edx, esi
	cmp	rax, rcx
	jne	.L47
.L46:
	mov	eax, edi
	shr	eax, 31
	add	eax, edi
	sar	eax
	cdqe
	mov	eax, DWORD PTR [r8+rax*4]
	leave
	.cfi_remember_state
	.cfi_def_cfa 7, 8
	ret
	.p2align 4,,10
	.p2align 3
.L54:
	.cfi_restore_state
	or	QWORD PTR -8[rsp+rdx], 0
	jmp	.L45
	.cfi_endproc
.LFE34:
	.size	vla, .-vla
	.p2align 4
	.globl	k_h1
	.type	k_h1, @function
k_h1:
.LFB10:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 16
	.cfi_def_cfa_offset 32
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	call	h1
	add	rsp, 16
	.cfi_def_cfa_offset 16
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE10:
	.size	k_h1, .-k_h1
	.p2align 4
	.globl	k_h1_tail
	.type	k_h1_tail, @function
k_h1_tail:
.LFB11:
	.cfi_startproc
	jmp	h1
	.cfi_endproc
.LFE11:
	.size	k_h1_tail, .-k_h1_tail
	.p2align 4
	.globl	k_h3
	.type	k_h3, @function
k_h3:
.LFB12:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 16
	.cfi_def_cfa_offset 32
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	call	h3
	add	rsp, 16
	.cfi_def_cfa_offset 16
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE12:
	.size	k_h3, .-k_h3
	.p2align 4
	.globl	k_h_after
	.type	k_h_after, @function
k_h_after:
.LFB14:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 16
	.cfi_def_cfa_offset 32
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	call	h_after
	add	rsp, 16
	.cfi_def_cfa_offset 16
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE14:
	.size	k_h_after, .-k_h_after
	.p2align 4
	.globl	k_i1
	.type	k_i1, @function
k_i1:
.LFB23:
	.cfi_startproc
	push	rbx
	.cfi_def_cfa_offset 16
	.cfi_offset 3, -16
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 16
	.cfi_def_cfa_offset 32
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	call	i1
	add	rsp, 16
	.cfi_def_cfa_offset 16
	pop	rbx
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE23:
	.size	k_i1, .-k_i1
	.p2align 4
	.globl	k_i3_tail
	.type	k_i3_tail, @function
k_i3_tail:
.LFB24:
	.cfi_startproc
	jmp	i3
	.cfi_endproc
.LFE24:
	.size	k_i3_tail, .-k_i3_tail
	.p2align 4
	.globl	k_made
	.type	k_made, @function
k_made:
.LFB27:
	.cfi_startproc
	push	rbp
	.cfi_def_cfa_offset 16
	.cfi_offset 6, -16
	mov	rbp, rsi
	push	rbx
	.cfi_def_cfa_offset 24
	.cfi_offset 3, -24
	mov	ebx, edi
	and	ebx, 15
	sub	rsp, 24
	.cfi_def_cfa_offset 48
	mov	rdi, rsp
	call	fill@PLT
	movsx	edi, BYTE PTR [rsp+rbx]
	mov	rsi, rbp
	call	made_kept
	add	rsp, 24
	.cfi_def_cfa_offset 24
	pop	rbx
	.cfi_def_cfa_offset 16
	pop	rbp
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE27:
	.size	k_made, .-k_made
	.p2align 4
	.globl	t_direct
	.type	t_direct, @function
t_direct:
.LFB30:
	.cfi_startproc
	add	edi, edi
	jmp	sink
	.cfi_endproc
.LFE30:
	.size	t_direct, .-t_direct
	.p2align 4
	.globl	t_after_keeper
	.type	t_after_keeper, @function
t_after_keeper:
.LFB31:
	.cfi_startproc
	call	plain
	mov	edi, eax
	jmp	sink
	.cfi_endproc
.LFE31:
	.size	t_after_keeper, .-t_after_keeper
	.p2align 4
	.globl	t_after_keeper_nontail
	.type	t_after_keeper_nontail, @function
t_after_keeper_nontail:
.LFB32:
	.cfi_startproc
	call	plain
	mov	edi, eax
	call	sink
	addsd	xmm0, QWORD PTR .LC1[rip]
	ret
	.cfi_endproc
.LFE32:
	.size	t_after_keeper_nontail, .-t_after_keeper_nontail
	.p2align 4
	.globl	k_drap
	.type	k_drap, @function
k_drap:
.LFB35:
	.cfi_startproc
	sub	rsp, 8
	.cfi_def_cfa_offset 16
	call	drap
	add	rsp, 8
	.cfi_def_cfa_offset 8
	mov	edi, eax
	jmp	sink
	.cfi_endproc
.LFE35:
	.size	k_drap, .-k_drap
	.p2align 4
	.globl	k_vla
	.type	k_vla, @function
k_vla:
.LFB36:
	.cfi_startproc
	sub	rsp, 8
	.cfi_def_cfa_offset 16
	call	vla
	add	rsp, 8
	.cfi_def_cfa_offset 8
	mov	edi, eax
	jmp	sink
	.cfi_endproc
.LFE36:
	.size	k_vla, .-k_vla
	.p2align 4
	.globl	k_vla2
	.type	k_vla2, @function
k_vla2:
.LFB37:
	.cfi_startproc
	sub	rsp, 8
	.cfi_def_cfa_offset 16
	call	vla
	mov	edi, eax
	call	sink
	addsd	xmm0, QWORD PTR .LC1[rip]
	add	rsp, 8
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE37:
	.size	k_vla2, .-k_vla2
	.p2align 4
	.globl	k_keep2
	.type	k_keep2, @function
k_keep2:
.LFB40:
	.cfi_startproc
	call	r_count
	mov	rdx, QWORD PTR G@GOTPCREL[rip]
	mov	DWORD PTR [rdx], eax
	call	r_use
	addsd	xmm0, QWORD PTR .LC1[rip]
	jmp	__x86_return_thunk
	.cfi_endproc
.LFE40:
	.size	k_keep2, .-k_keep2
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
	.align 8
.LC1:
	.long	0
	.long	1072693248
	.section	.text.__x86_return_thunk,"axG",@progbits,__x86_return_thunk,comdat
	.globl	__x86_return_thunk
	.hidden	__x86_return_thunk
	.type	__x86_return_thunk, @function
__x86_return_thunk:
.LFB41:
	.cfi_startproc
	call	.LIND1
.LIND0:
	pause
	lfence
	jmp	.LIND0
.LIND1:
	.cfi_def_cfa_offset 16
	lea	rsp, 8[rsp]
	ret
	.cfi_endproc
.LFE41:
# Hand-written, without unwind information. skip returns one frame up
# (its stack pointer eight bytes above entry) without storing into that
# slot; skip_caller calls it with no trap after the call, so this is not a
# return thunk and what skip_caller leaves is not known. k_skip hands d
# (XMM0) to sink across skip_caller. k_own_thunk returns d * d through a
# return thunk of its own: its call returns into a trap, and the callee
# pops the address the call pushed.
	.text
	.p2align 4
	.type	skip, @function
skip:
	lea	rsp, 8[rsp]
	ret
	.size	skip, .-skip
	.p2align 4
	.type	skip_caller, @function
skip_caller:
	call	skip
	ret
	.size	skip_caller, .-skip_caller
	.p2align 4
	.globl	k_skip
	.type	k_skip, @function
k_skip:
	push	rbx
	mov	ebx, edi
	call	skip_caller
	mov	edi, ebx
	call	sink
	addsd	xmm0, QWORD PTR .LC1[rip]
	pop	rbx
	ret
	.size	k_skip, .-k_skip
	.p2align 4
	.globl	k_own_thunk
	.type	k_own_thunk, @function
k_own_thunk:
	mulsd	xmm0, xmm0
	call	.Lown_pop
.Lown_trap:
	pause
	lfence
	jmp	.Lown_trap
.Lown_pop:
	lea	rsp, 8[rsp]
	ret
	.size	k_own_thunk, .-k_own_thunk
	.section	.note.GNU-stack,"",@progbits
