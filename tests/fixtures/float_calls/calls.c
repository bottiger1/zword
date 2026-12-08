/* Floating-point arguments and results, compiled for the float_calls
   fixture (see README.md). */

#define NOINLINE __attribute__((noinline))

struct vec {
    float x;
    float y;
};

/* Results in XMM0 only the return reads. */
NOINLINE float get_x(const struct vec *v) { return v->x; }
NOINLINE double twice(double a) { return a + a; }

/* The parameter in XMM0 reaches the return unchanged: `void` and
   `float set_x(struct vec *v, float x) { v->x = x; return x; }` compile
   to the same code. */
NOINLINE void set_x(struct vec *v, float x) { v->x = x; }

/* A result in RAX; the stored sum is left in XMM0. */
NOINLINE int store_sum(float *out, float a, float b) {
    *out = a + b;
    return 1;
}

/* Mixed integer and floating-point parameters. */
NOINLINE float scale(float a, float b) { return a * b; }
NOINLINE double mix(int n, double x, const char *s, float y) {
    return n * x + y + s[0];
}

/* Callers: floating-point arguments written for the call. */
double use_calls(int k, const char *s) {
    return mix(k, 2.5, s, 1.5f) + scale(1.0f, (float)k);
}

typedef double (*binary)(double, double);
double apply(binary f, double a) { return f(a, 0.25); }

NOINLINE double hyp(double a, double b) { return __builtin_sqrt(a * a + b * b); }
double use_hyp(double a) { return hyp(a, 3.0) * 2.0; }

#if defined(__ELF__)
/* A product left in XMM0 that a jump out of the function passes on one
   path and the return leaves on the other: no certain result. Written in
   assembly so that the product comes before the branch. */
struct sink;
void forward_twice(struct sink *s, float x);
__asm__(".text\n"
        ".p2align 4\n"
        ".type forward_twice,@function\n"
        "forward_twice:\n"
        ".cfi_startproc\n"
        "  addss %xmm0, %xmm0\n"
        "  testq %rdi, %rdi\n"
        "  je 1f\n"
        "  jmpq *(%rdi)\n"
        "1:\n"
        "  retq\n"
        ".cfi_endproc\n"
        ".size forward_twice, .-forward_twice\n");
void use_forward(struct sink *s) { forward_twice(s, 1.5f); }
#endif

__attribute__((visibility("default"))) int entry(void) { return 0; }
