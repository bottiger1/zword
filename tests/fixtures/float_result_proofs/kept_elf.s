# gcc 13.3 -O2 -fPIC -fno-stack-protector -fcf-protection=none -masm=intel -S
# of the C below (-fipa-ra keeps a double in XMM0 across an int callee
# whose XMM0 nothing answers: a chain past the depth limit, or an
# instruction of unknown effect; dd1 is a double chain past the limit,
# l1 an int chain past the limit that reads its double argument).
# The CFI directives stay: the frame table marks each function start.
#
#   #define LOCAL static __attribute__((noinline, noclone))
#   long G;
#   double T[64];
#   LOCAL double dg(long x) { return T[x & 63] * 3.0; }
#   LOCAL long i7(long x) { return x * 7 + 1; }
#   LOCAL long i6(long x) { G++; return i7(x + 1); }
#   LOCAL long i5(long x) { G++; return i6(x + 1); }
#   LOCAL long i4(long x) { G++; return i5(x + 1); }
#   LOCAL long i3(long x) { G++; return i4(x + 1); }
#   LOCAL long i2(long x) { G++; return i3(x + 1); }
#   LOCAL long i1(long x) { G++; return i2(x + 1); }
#   LOCAL long rd(long x) { unsigned long v; __asm__ volatile("rdrand %0" : "=r"(v)); return v ^ x; }
#   LOCAL long ia(long x) { G += x; return G * 3; }
#   LOCAL double dd7(double x) { return x * T[1]; }
#   LOCAL double dd6(double x) { G++; return dd7(x + 1.0); }
#   LOCAL double dd5(double x) { G++; return dd6(x + 1.0); }
#   LOCAL double dd4(double x) { G++; return dd5(x + 1.0); }
#   LOCAL double dd3(double x) { G++; return dd4(x + 1.0); }
#   LOCAL double dd2(double x) { G++; return dd3(x + 1.0); }
#   LOCAL double dd1(double x) { G++; return dd2(x + 1.0); }
#   double h_deep(long i) { double v = dg(i); i1(i); return v; }
#   double h_rdrand(long i) { double v = dg(i); rd(i); return v; }
#   double mix_ptr(double d, long x, double (*p)(long)) { if (x > 5) { ia(x); return d; } return p(x); }
#   LOCAL double wdeep(long x) { return dg(x + 1) ; }
#   double mix_two(double d, long x) { if (x > 5) { ia(x); return d; } if (x < -5) return dg(x); return wdeep(x); }
#   double v_write(long i) { double v = T[i & 63] * 2.0; i1(i); return v; }
#   double v_through(long i) { double v = dg(i); ia(i); i1(i); return v; }
#   double v_entry(double d, long i) { i1(i); return d; }
#   double wrap(double x) { return dd1(x); }
#   double wrap_call(double x) { G = 5; return dd1(x * 2.0); }
#   LOCAL double rx(double x) { T[2] = x; return dd1(x); }
#   double wrap_read(double x) { return rx(x); }
#   double wrap_read_call(double x) { G = 7; return rx(x * 2.0); }
#   LOCAL long l7(double x) { return (long)x * 3; }
#   LOCAL long l6(double x) { G++; return l7(x); }
#   LOCAL long l5(double x) { G++; return l6(x); }
#   LOCAL long l4(double x) { G++; return l5(x); }
#   LOCAL long l3(double x) { G++; return l4(x); }
#   LOCAL long l2(double x) { G++; return l3(x); }
#   LOCAL long l1(double x) { G += (long)x; return l2(x); }
#   double r_keep(double d) { G = l1(d); return d; }
#   double r_keep2(double d) { l1(d); return d; }
#   long r_fwd(double d) { return l1(d); }
	.intel_syntax noprefix
	.text
	.p2align 4
	.type	dg, @function
dg:
.LFB0:
	.cfi_startproc
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	and	edi, 63
	movsd	xmm0, QWORD PTR .LC0[rip]
	mulsd	xmm0, QWORD PTR [rax+rdi*8]
	ret
	.cfi_endproc
.LFE0:
	.size	dg, .-dg
	.p2align 4
	.type	i7, @function
i7:
.LFB1:
	.cfi_startproc
	lea	rax, 0[0+rdi*8]
	sub	rax, rdi
	add	rax, 1
	ret
	.cfi_endproc
.LFE1:
	.size	i7, .-i7
	.p2align 4
	.type	i6, @function
i6:
.LFB2:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i7
	.cfi_endproc
.LFE2:
	.size	i6, .-i6
	.p2align 4
	.type	i5, @function
i5:
.LFB3:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i6
	.cfi_endproc
.LFE3:
	.size	i5, .-i5
	.p2align 4
	.type	i4, @function
i4:
.LFB4:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i5
	.cfi_endproc
.LFE4:
	.size	i4, .-i4
	.p2align 4
	.type	i3, @function
i3:
.LFB5:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i4
	.cfi_endproc
.LFE5:
	.size	i3, .-i3
	.p2align 4
	.type	i2, @function
i2:
.LFB6:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i3
	.cfi_endproc
.LFE6:
	.size	i2, .-i2
	.p2align 4
	.type	i1, @function
i1:
.LFB7:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i2
	.cfi_endproc
.LFE7:
	.size	i1, .-i1
	.p2align 4
	.type	rd, @function
rd:
.LFB8:
	.cfi_startproc
#APP

	rdrand rax

#NO_APP
	xor	rax, rdi
	ret
	.cfi_endproc
.LFE8:
	.size	rd, .-rd
	.p2align 4
	.type	ia, @function
ia:
.LFB9:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, QWORD PTR [rax]
	mov	QWORD PTR [rax], rdi
	lea	rax, [rdi+rdi*2]
	ret
	.cfi_endproc
.LFE9:
	.size	ia, .-ia
	.p2align 4
	.type	dd7, @function
dd7:
.LFB10:
	.cfi_startproc
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	mulsd	xmm0, QWORD PTR 8[rax]
	ret
	.cfi_endproc
.LFE10:
	.size	dd7, .-dd7
	.p2align 4
	.type	dd6, @function
dd6:
.LFB11:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	addsd	xmm0, QWORD PTR .LC1[rip]
	add	QWORD PTR [rax], 1
	jmp	dd7
	.cfi_endproc
.LFE11:
	.size	dd6, .-dd6
	.p2align 4
	.type	dd5, @function
dd5:
.LFB12:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	addsd	xmm0, QWORD PTR .LC1[rip]
	add	QWORD PTR [rax], 1
	jmp	dd6
	.cfi_endproc
.LFE12:
	.size	dd5, .-dd5
	.p2align 4
	.type	dd4, @function
dd4:
.LFB13:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	addsd	xmm0, QWORD PTR .LC1[rip]
	add	QWORD PTR [rax], 1
	jmp	dd5
	.cfi_endproc
.LFE13:
	.size	dd4, .-dd4
	.p2align 4
	.type	dd3, @function
dd3:
.LFB14:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	addsd	xmm0, QWORD PTR .LC1[rip]
	add	QWORD PTR [rax], 1
	jmp	dd4
	.cfi_endproc
.LFE14:
	.size	dd3, .-dd3
	.p2align 4
	.type	dd2, @function
dd2:
.LFB15:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	addsd	xmm0, QWORD PTR .LC1[rip]
	add	QWORD PTR [rax], 1
	jmp	dd3
	.cfi_endproc
.LFE15:
	.size	dd2, .-dd2
	.p2align 4
	.type	dd1, @function
dd1:
.LFB16:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	addsd	xmm0, QWORD PTR .LC1[rip]
	add	QWORD PTR [rax], 1
	jmp	dd2
	.cfi_endproc
.LFE16:
	.size	dd1, .-dd1
	.p2align 4
	.type	wdeep, @function
wdeep:
.LFB20:
	.cfi_startproc
	add	rdi, 1
	jmp	dg
	.cfi_endproc
.LFE20:
	.size	wdeep, .-wdeep
	.p2align 4
	.type	rx, @function
rx:
.LFB27:
	.cfi_startproc
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	movsd	QWORD PTR 16[rax], xmm0
	jmp	dd1
	.cfi_endproc
.LFE27:
	.size	rx, .-rx
	.p2align 4
	.type	l7, @function
l7:
.LFB30:
	.cfi_startproc
	cvttsd2si	rax, xmm0
	lea	rax, [rax+rax*2]
	ret
	.cfi_endproc
.LFE30:
	.size	l7, .-l7
	.p2align 4
	.type	l6, @function
l6:
.LFB31:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	QWORD PTR [rax], 1
	jmp	l7
	.cfi_endproc
.LFE31:
	.size	l6, .-l6
	.p2align 4
	.type	l5, @function
l5:
.LFB32:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	QWORD PTR [rax], 1
	jmp	l6
	.cfi_endproc
.LFE32:
	.size	l5, .-l5
	.p2align 4
	.type	l4, @function
l4:
.LFB33:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	QWORD PTR [rax], 1
	jmp	l5
	.cfi_endproc
.LFE33:
	.size	l4, .-l4
	.p2align 4
	.type	l3, @function
l3:
.LFB34:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	QWORD PTR [rax], 1
	jmp	l4
	.cfi_endproc
.LFE34:
	.size	l3, .-l3
	.p2align 4
	.type	l2, @function
l2:
.LFB35:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	QWORD PTR [rax], 1
	jmp	l3
	.cfi_endproc
.LFE35:
	.size	l2, .-l2
	.p2align 4
	.type	l1, @function
l1:
.LFB36:
	.cfi_startproc
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	cvttsd2si	rdx, xmm0
	add	QWORD PTR [rax], rdx
	jmp	l2
	.cfi_endproc
.LFE36:
	.size	l1, .-l1
	.p2align 4
	.globl	h_deep
	.type	h_deep, @function
h_deep:
.LFB17:
	.cfi_startproc
	mov	rdx, rdi
	call	dg
	mov	rdi, rdx
	call	i1
	ret
	.cfi_endproc
.LFE17:
	.size	h_deep, .-h_deep
	.p2align 4
	.globl	h_rdrand
	.type	h_rdrand, @function
h_rdrand:
.LFB18:
	.cfi_startproc
	mov	rdx, rdi
	call	dg
	mov	rdi, rdx
	call	rd
	ret
	.cfi_endproc
.LFE18:
	.size	h_rdrand, .-h_rdrand
	.p2align 4
	.globl	mix_ptr
	.type	mix_ptr, @function
mix_ptr:
.LFB19:
	.cfi_startproc
	cmp	rdi, 5
	jg	.L34
	jmp	rsi
	.p2align 4,,10
	.p2align 3
.L34:
	sub	rsp, 8
	.cfi_def_cfa_offset 16
	call	ia
	add	rsp, 8
	.cfi_def_cfa_offset 8
	ret
	.cfi_endproc
.LFE19:
	.size	mix_ptr, .-mix_ptr
	.p2align 4
	.globl	mix_two
	.type	mix_two, @function
mix_two:
.LFB21:
	.cfi_startproc
	cmp	rdi, 5
	jg	.L42
	cmp	rdi, -5
	jl	.L43
	jmp	wdeep
	.p2align 4,,10
	.p2align 3
.L43:
	jmp	dg
	.p2align 4,,10
	.p2align 3
.L42:
	call	ia
	ret
	.cfi_endproc
.LFE21:
	.size	mix_two, .-mix_two
	.p2align 4
	.globl	v_write
	.type	v_write, @function
v_write:
.LFB22:
	.cfi_startproc
	mov	rdx, rdi
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	and	edx, 63
	movsd	xmm0, QWORD PTR [rax+rdx*8]
	addsd	xmm0, xmm0
	call	i1
	ret
	.cfi_endproc
.LFE22:
	.size	v_write, .-v_write
	.p2align 4
	.globl	v_through
	.type	v_through, @function
v_through:
.LFB23:
	.cfi_startproc
	mov	rdx, rdi
	call	dg
	mov	rdi, rdx
	call	ia
	mov	rdi, rdx
	call	i1
	ret
	.cfi_endproc
.LFE23:
	.size	v_through, .-v_through
	.p2align 4
	.globl	v_entry
	.type	v_entry, @function
v_entry:
.LFB24:
	.cfi_startproc
	call	i1
	ret
	.cfi_endproc
.LFE24:
	.size	v_entry, .-v_entry
	.p2align 4
	.globl	wrap
	.type	wrap, @function
wrap:
.LFB25:
	.cfi_startproc
	jmp	dd1
	.cfi_endproc
.LFE25:
	.size	wrap, .-wrap
	.p2align 4
	.globl	wrap_call
	.type	wrap_call, @function
wrap_call:
.LFB26:
	.cfi_startproc
	addsd	xmm0, xmm0
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	mov	QWORD PTR [rax], 5
	jmp	dd1
	.cfi_endproc
.LFE26:
	.size	wrap_call, .-wrap_call
	.p2align 4
	.globl	wrap_read
	.type	wrap_read, @function
wrap_read:
.LFB28:
	.cfi_startproc
	jmp	rx
	.cfi_endproc
.LFE28:
	.size	wrap_read, .-wrap_read
	.p2align 4
	.globl	wrap_read_call
	.type	wrap_read_call, @function
wrap_read_call:
.LFB29:
	.cfi_startproc
	addsd	xmm0, xmm0
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	mov	QWORD PTR [rax], 7
	jmp	rx
	.cfi_endproc
.LFE29:
	.size	wrap_read_call, .-wrap_read_call
	.p2align 4
	.globl	r_keep
	.type	r_keep, @function
r_keep:
.LFB37:
	.cfi_startproc
	call	l1
	mov	rdx, QWORD PTR G@GOTPCREL[rip]
	mov	QWORD PTR [rdx], rax
	ret
	.cfi_endproc
.LFE37:
	.size	r_keep, .-r_keep
	.p2align 4
	.globl	r_keep2
	.type	r_keep2, @function
r_keep2:
.LFB38:
	.cfi_startproc
	call	l1
	ret
	.cfi_endproc
.LFE38:
	.size	r_keep2, .-r_keep2
	.p2align 4
	.globl	r_fwd
	.type	r_fwd, @function
r_fwd:
.LFB39:
	.cfi_startproc
	jmp	l1
	.cfi_endproc
.LFE39:
	.size	r_fwd, .-r_fwd
	.globl	T
	.bss
	.align 32
	.type	T, @object
	.size	T, 512
T:
	.zero	512
	.globl	G
	.align 8
	.type	G, @object
	.size	G, 8
G:
	.zero	8
	.section	.rodata.cst8,"aM",@progbits,8
	.align 8
.LC0:
	.long	0
	.long	1074266112
	.align 8
.LC1:
	.long	0
	.long	1072693248
	.section	.note.GNU-stack,"",@progbits
