# gcc 11.4 -O2 -fPIC -fno-stack-protector -fcf-protection=none -masm=intel -S
# of the C below (-fipa-ra keeps the double dg returns in XMM0 across a
# later int callee whose XMM0 nothing answers: a chain past the depth
# limit, or an instruction of unknown effect):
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
#   double h_deep(long i) { double v = dg(i); i1(i); return v; }
#   double h_rdrand(long i) { double v = dg(i); rd(i); return v; }
#   /* Mixed exits, more variants: keeper exit plus a pointer forward; keeper
#      exit plus a deep (unknown) forward. */
#   LOCAL long ia(long x) { G += x; return G * 3; }
#   double mix_ptr(double d, long x, double (*p)(long)) { if (x > 5) { ia(x); return d; } return p(x); }
#   LOCAL double wdeep(long x) { return dg(x + 1) ; }
#   double mix_two(double d, long x) { if (x > 5) { ia(x); return d; } if (x < -5) return dg(x); return wdeep(x); }
	.intel_syntax noprefix
	.text
	.p2align 4
	.type	dg, @function
dg:
.LFB0:
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	and	edi, 63
	movsd	xmm0, QWORD PTR .LC0[rip]
	mulsd	xmm0, QWORD PTR [rax+rdi*8]
	ret
.LFE0:
	.size	dg, .-dg
	.p2align 4
	.type	i7, @function
i7:
.LFB1:
	lea	rax, 0[0+rdi*8]
	sub	rax, rdi
	add	rax, 1
	ret
.LFE1:
	.size	i7, .-i7
	.p2align 4
	.type	i6, @function
i6:
.LFB2:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i7
.LFE2:
	.size	i6, .-i6
	.p2align 4
	.type	i5, @function
i5:
.LFB3:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i6
.LFE3:
	.size	i5, .-i5
	.p2align 4
	.type	i4, @function
i4:
.LFB4:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i5
.LFE4:
	.size	i4, .-i4
	.p2align 4
	.type	i3, @function
i3:
.LFB5:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i4
.LFE5:
	.size	i3, .-i3
	.p2align 4
	.type	i2, @function
i2:
.LFB6:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i3
.LFE6:
	.size	i2, .-i2
	.p2align 4
	.type	i1, @function
i1:
.LFB7:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, 1
	add	QWORD PTR [rax], 1
	jmp	i2
.LFE7:
	.size	i1, .-i1
	.p2align 4
	.type	rd, @function
rd:
.LFB8:
#APP

	rdrand rax

#NO_APP
	xor	rax, rdi
	ret
.LFE8:
	.size	rd, .-rd
	.p2align 4
	.type	ia, @function
ia:
.LFB11:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	rdi, QWORD PTR [rax]
	mov	QWORD PTR [rax], rdi
	lea	rax, [rdi+rdi*2]
	ret
.LFE11:
	.size	ia, .-ia
	.p2align 4
	.type	wdeep, @function
wdeep:
.LFB13:
	add	rdi, 1
	jmp	dg
.LFE13:
	.size	wdeep, .-wdeep
	.p2align 4
	.globl	h_deep
	.type	h_deep, @function
h_deep:
.LFB9:
	mov	r8, rdi
	call	dg
	mov	rdi, r8
	call	i1
	ret
.LFE9:
	.size	h_deep, .-h_deep
	.p2align 4
	.globl	h_rdrand
	.type	h_rdrand, @function
h_rdrand:
.LFB10:
	mov	r8, rdi
	call	dg
	mov	rdi, r8
	call	rd
	ret
.LFE10:
	.size	h_rdrand, .-h_rdrand
	.p2align 4
	.globl	mix_ptr
	.type	mix_ptr, @function
mix_ptr:
.LFB12:
	cmp	rdi, 5
	jg	.L19
	jmp	rsi
	.p2align 4,,10
	.p2align 3
.L19:
	sub	rsp, 8
	call	ia
	add	rsp, 8
	ret
.LFE12:
	.size	mix_ptr, .-mix_ptr
	.p2align 4
	.globl	mix_two
	.type	mix_two, @function
mix_two:
.LFB14:
	cmp	rdi, 5
	jg	.L27
	cmp	rdi, -5
	jl	.L28
	jmp	wdeep
	.p2align 4,,10
	.p2align 3
.L28:
	jmp	dg
	.p2align 4,,10
	.p2align 3
.L27:
	call	ia
	ret
.LFE14:
	.size	mix_two, .-mix_two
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
	.section	.note.GNU-stack,"",@progbits
