# The assembly clang 20.1 gives for this C (clang -target
# x86_64-windows-gnu -O2 -fomit-frame-pointer -S); the callees are in
# wfloat_ext_pe.s.
#
# /* Microsoft x64 functions whose result is in XMM0, or may be. */
# double imp_d(double);
# float ext_f(void *);
# int ext_i(int);
# extern volatile int G;
#
# double w_keep(double x) { double r = imp_d(x); G = 1; return r; }
# double w_fwd(double x) { return imp_d(x); }
# float w_zero_or(void *p, int c) { if (c) return ext_f(p); return 0.0f; }
# float w_pos(float x, float *out)
# {
#     if (x > 0.0f) {
#         *out = x;
#         return ext_f(out);
#     }
#     return 0.0f;
# }
# float w_same(float x) { G = 2; return x; }
# void w_void(int *p) { *p = ext_i(*p); }
# int w_int(int a) { ext_i(a); return 1; }
# void w_store(int *p) { *p = 1; }
# __attribute__((noinline)) float w_left(float x) { G = 3; return x; }
# void w_user(void) { w_left(1.0f); G = 4; }

	.def	@feat.00;
	.scl	3;
	.type	0;
	.endef
	.globl	@feat.00
.set @feat.00, 0
	.file	"wfloat.c"
	.def	w_keep;
	.scl	2;
	.type	32;
	.endef
	.text
	.globl	w_keep                          # -- Begin function w_keep
	.p2align	4
w_keep:                                 # @w_keep
.seh_proc w_keep
# %bb.0:
	subq	$40, %rsp
	.seh_stackalloc 40
	.seh_endprologue
	callq	imp_d
	movq	.refptr.G(%rip), %rax
	movl	$1, (%rax)
	addq	$40, %rsp
	retq
	.seh_endproc
                                        # -- End function
	.def	w_fwd;
	.scl	2;
	.type	32;
	.endef
	.globl	w_fwd                           # -- Begin function w_fwd
	.p2align	4
w_fwd:                                  # @w_fwd
# %bb.0:
	jmp	imp_d                           # TAILCALL
                                        # -- End function
	.def	w_zero_or;
	.scl	2;
	.type	32;
	.endef
	.globl	w_zero_or                       # -- Begin function w_zero_or
	.p2align	4
w_zero_or:                              # @w_zero_or
# %bb.0:
	testl	%edx, %edx
	jne	ext_f                           # TAILCALL
# %bb.1:
	xorps	%xmm0, %xmm0
	retq
                                        # -- End function
	.def	w_pos;
	.scl	2;
	.type	32;
	.endef
	.globl	w_pos                           # -- Begin function w_pos
	.p2align	4
w_pos:                                  # @w_pos
# %bb.0:
	xorps	%xmm1, %xmm1
	ucomiss	%xmm1, %xmm0
	jbe	.LBB3_1
# %bb.2:
	movss	%xmm0, (%rdx)
	movq	%rdx, %rcx
	jmp	ext_f                           # TAILCALL
.LBB3_1:
	xorps	%xmm0, %xmm0
	retq
                                        # -- End function
	.def	w_same;
	.scl	2;
	.type	32;
	.endef
	.globl	w_same                          # -- Begin function w_same
	.p2align	4
w_same:                                 # @w_same
# %bb.0:
	movq	.refptr.G(%rip), %rax
	movl	$2, (%rax)
	retq
                                        # -- End function
	.def	w_void;
	.scl	2;
	.type	32;
	.endef
	.globl	w_void                          # -- Begin function w_void
	.p2align	4
w_void:                                 # @w_void
.seh_proc w_void
# %bb.0:
	pushq	%rsi
	.seh_pushreg %rsi
	subq	$32, %rsp
	.seh_stackalloc 32
	.seh_endprologue
	movq	%rcx, %rsi
	movl	(%rcx), %ecx
	callq	ext_i
	movl	%eax, (%rsi)
	addq	$32, %rsp
	popq	%rsi
	retq
	.seh_endproc
                                        # -- End function
	.def	w_int;
	.scl	2;
	.type	32;
	.endef
	.globl	w_int                           # -- Begin function w_int
	.p2align	4
w_int:                                  # @w_int
.seh_proc w_int
# %bb.0:
	subq	$40, %rsp
	.seh_stackalloc 40
	.seh_endprologue
	callq	ext_i
	movl	$1, %eax
	addq	$40, %rsp
	retq
	.seh_endproc
                                        # -- End function
	.def	w_store;
	.scl	2;
	.type	32;
	.endef
	.globl	w_store                         # -- Begin function w_store
	.p2align	4
w_store:                                # @w_store
# %bb.0:
	movl	$1, (%rcx)
	retq
                                        # -- End function
	.def	w_left;
	.scl	2;
	.type	32;
	.endef
	.globl	w_left                          # -- Begin function w_left
	.p2align	4
w_left:                                 # @w_left
# %bb.0:
	movq	.refptr.G(%rip), %rax
	movl	$3, (%rax)
	retq
                                        # -- End function
	.def	w_user;
	.scl	2;
	.type	32;
	.endef
	.section	.rdata,"dr"
	.p2align	2, 0x0                          # -- Begin function w_user
.LCPI9_0:
	.long	0x3f800000                      # float 1
	.text
	.globl	w_user
	.p2align	4
w_user:                                 # @w_user
.seh_proc w_user
# %bb.0:
	subq	$40, %rsp
	.seh_stackalloc 40
	.seh_endprologue
	movss	.LCPI9_0(%rip), %xmm0           # xmm0 = [1.0E+0,0.0E+0,0.0E+0,0.0E+0]
	callq	w_left
	movq	.refptr.G(%rip), %rax
	movl	$4, (%rax)
	addq	$40, %rsp
	retq
	.seh_endproc
                                        # -- End function
	.section	.rdata$.refptr.G,"dr",discard,.refptr.G
	.p2align	3, 0x0
	.globl	.refptr.G
.refptr.G:
	.quad	G
	.addrsig
	.addrsig_sym G
