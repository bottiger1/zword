# gcc 11.4 -O2 -fPIC -fno-stack-protector -fcf-protection=none -masm=intel -S
# of the C below (-fipa-ra keeps d in XMM0 across ia, which writes no XMM
# register):
#
#   #define LOCAL static __attribute__((noinline, noclone))
#   int G;
#   double T[64];
#   extern double g(int);
#   LOCAL int ia(int x) { G += x; return G * 3; }
#   LOCAL double db(int x) { return T[x & 63] * 2.0; }
#   double mix_entry(double d, int x) { if (x > 5) { ia(x); return d; } return db(x); }
#   double mix_made(int x) { double d = T[x & 7] + 1.0; if (x > 5) { ia(x); return d; } return db(x); }
#   long double ld_after(int x) { g(x); return 2.5L; }
#   double after_call(int x) { g(x); return 1.0; }
#   double after_call2(int x) { ia(x); return 1.5; }
	.intel_syntax noprefix
	.text
	.p2align 4
	.type	ia, @function
ia:
.LFB0:
	mov	rax, QWORD PTR G@GOTPCREL[rip]
	add	edi, DWORD PTR [rax]
	mov	DWORD PTR [rax], edi
	lea	eax, [rdi+rdi*2]
	ret
.LFE0:
	.size	ia, .-ia
	.p2align 4
	.type	db, @function
db:
.LFB1:
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	and	edi, 63
	movsd	xmm0, QWORD PTR [rax+rdi*8]
	addsd	xmm0, xmm0
	ret
.LFE1:
	.size	db, .-db
	.p2align 4
	.globl	mix_entry
	.type	mix_entry, @function
mix_entry:
.LFB2:
	cmp	edi, 5
	jg	.L8
	jmp	db
	.p2align 4,,10
	.p2align 3
.L8:
	call	ia
	ret
.LFE2:
	.size	mix_entry, .-mix_entry
	.p2align 4
	.globl	mix_made
	.type	mix_made, @function
mix_made:
.LFB3:
	cmp	edi, 5
	jg	.L13
	jmp	db
	.p2align 4,,10
	.p2align 3
.L13:
	mov	edx, edi
	mov	rax, QWORD PTR T@GOTPCREL[rip]
	movsd	xmm0, QWORD PTR .LC0[rip]
	and	edx, 7
	addsd	xmm0, QWORD PTR [rax+rdx*8]
	call	ia
	ret
.LFE3:
	.size	mix_made, .-mix_made
	.p2align 4
	.globl	ld_after
	.type	ld_after, @function
ld_after:
.LFB4:
	sub	rsp, 8
	call	g@PLT
	fld	DWORD PTR .LC1[rip]
	add	rsp, 8
	ret
.LFE4:
	.size	ld_after, .-ld_after
	.p2align 4
	.globl	after_call
	.type	after_call, @function
after_call:
.LFB5:
	sub	rsp, 8
	call	g@PLT
	movsd	xmm0, QWORD PTR .LC0[rip]
	add	rsp, 8
	ret
.LFE5:
	.size	after_call, .-after_call
	.p2align 4
	.globl	after_call2
	.type	after_call2, @function
after_call2:
.LFB6:
	call	ia
	movsd	xmm0, QWORD PTR .LC3[rip]
	ret
.LFE6:
	.size	after_call2, .-after_call2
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
	.long	1072693248
	.section	.rodata.cst4,"aM",@progbits,4
	.align 4
.LC1:
	.long	1075838976
	.section	.rodata.cst8
	.align 8
.LC3:
	.long	0
	.long	1073217536
	.section	.note.GNU-stack,"",@progbits
