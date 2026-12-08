/* Scalar idioms of compilers that are not this one's, written in assembly
   for the float_idioms fixture (see README.md): packed conversions of a
   scalar, sign masks from read-only data, constants and equality compares
   without parity checks. */

#if defined(_WIN32)
#define ARG0 "%ecx"
#define PTR0 "%rcx"
#define PTR1 "%rdx"
#define RODATA ".section .rdata,\"dr\"\n"
#else
#define ARG0 "%edi"
#define PTR0 "%rdi"
#define PTR1 "%rdi"
/* Above the first page, where constants may be addresses. */
#define RODATA ".section .rodata\n.p2align 12\n"
#endif

#define FUNCTION(name, body) __asm__(".text\n.p2align 4\n" #name ":\n" body "  ret\n");

float int_to_float(int i);
double float_to_double(const float *p);
float double_to_float(const double *p);
float negate_float(float f);
double absolute_double(double d);
float tenth_of(float f);
int equal_floats(float a, float b);
void store_truncated(float f, int *out);

/* movd + cvtdq2ps: (float)i. */
FUNCTION(int_to_float, "  movd " ARG0 ", %xmm0\n  cvtdq2ps %xmm0, %xmm0\n")
/* cvtps2pd and cvtpd2ps of a scalar load. */
FUNCTION(float_to_double, "  movss (" PTR0 "), %xmm0\n  cvtps2pd %xmm0, %xmm0\n")
FUNCTION(double_to_float, "  movsd (" PTR0 "), %xmm0\n  cvtpd2ps %xmm0, %xmm0\n")
/* xorps and andpd with sign masks. */
FUNCTION(negate_float, "  xorps sign_mask(%rip), %xmm0\n")
FUNCTION(absolute_double, "  andpd magnitude_mask(%rip), %xmm0\n")
/* A constant from read-only data. */
FUNCTION(tenth_of, "  mulss tenth(%rip), %xmm0\n")
/* Equality without a parity check, as fast floating-point code compiles. */
FUNCTION(equal_floats, "  xorl %eax, %eax\n  ucomiss %xmm1, %xmm0\n  sete %al\n")
/* A truncated conversion stored as 32 bits. */
FUNCTION(store_truncated, "  cvttss2si %xmm0, %eax\n  movl %eax, (" PTR1 ")\n")

__asm__(RODATA ".p2align 4\n"
        "sign_mask: .long 0x80000000, 0x80000000, 0x80000000, 0x80000000\n"
        "magnitude_mask: .quad 0x7fffffffffffffff, 0x7fffffffffffffff\n"
        "tenth: .long 0x3dcccccd\n");

__attribute__((visibility("default"))) long entry(int i, float f, double d, int *out) {
    float fs[1] = {f};
    double ds[1] = {d};
    store_truncated(f, out);
    return (long)int_to_float(i) + (long)float_to_double(fs) + (long)double_to_float(ds) +
           (long)negate_float(f) + (long)absolute_double(d) + (long)tenth_of(f) +
           equal_floats(f, f);
}
