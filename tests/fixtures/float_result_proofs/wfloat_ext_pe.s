# The assembly clang 20.1 gives for this C (as for wfloat_pe.s).
#
# volatile int G;
# __attribute__((noinline)) double imp_d(double x) { return x * 3.0 + G; }
# __attribute__((noinline)) float ext_f(void *p) { return *(float *)p * 0.5f; }
# __attribute__((noinline)) int ext_i(int a) { G = a; return a + G; }
# void entry(void) {}

	.def	@feat.00;
	.scl	3;
	.type	0;
	.endef
	.globl	@feat.00
.set @feat.00, 0
	.file	"wext.c"
	.def	imp_d;
	.scl	2;
	.type	32;
	.endef
	.section	.rdata,"dr"
	.p2align	3, 0x0                          # -- Begin function imp_d
.LCPI0_0:
	.quad	0x4008000000000000              # double 3
	.text
	.globl	imp_d
	.p2align	4
imp_d:                                  # @imp_d
# %bb.0:
	cvtsi2sdl	G(%rip), %xmm1
	mulsd	.LCPI0_0(%rip), %xmm0
	addsd	%xmm1, %xmm0
	retq
                                        # -- End function
	.def	ext_f;
	.scl	2;
	.type	32;
	.endef
	.section	.rdata,"dr"
	.p2align	2, 0x0                          # -- Begin function ext_f
.LCPI1_0:
	.long	0x3f000000                      # float 0.5
	.text
	.globl	ext_f
	.p2align	4
ext_f:                                  # @ext_f
# %bb.0:
	movss	(%rcx), %xmm0                   # xmm0 = mem[0],zero,zero,zero
	mulss	.LCPI1_0(%rip), %xmm0
	retq
                                        # -- End function
	.def	ext_i;
	.scl	2;
	.type	32;
	.endef
	.globl	ext_i                           # -- Begin function ext_i
	.p2align	4
ext_i:                                  # @ext_i
# %bb.0:
	movl	%ecx, %eax
	movl	%ecx, G(%rip)
	addl	G(%rip), %eax
	retq
                                        # -- End function
	.def	entry;
	.scl	2;
	.type	32;
	.endef
	.globl	entry                           # -- Begin function entry
	.p2align	4
entry:                                  # @entry
# %bb.0:
	retq
                                        # -- End function
	.bss
	.globl	G                               # @G
	.p2align	2, 0x0
G:
	.long	0                               # 0x0

	.addrsig
	.addrsig_sym G
