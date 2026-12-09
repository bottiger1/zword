/* x87 code: the remainder loops GCC emits for fmodf, fmod, fmodl and
 * remainderf under -ffast-math (written out in assembly, since clang calls
 * the library instead; each function then returns 0), and long double conversions, negation, absolute
 * value and comparison, which clang compiles to x87 instructions. Built by
 * build.sh; never run. */

#ifdef _WIN32
#define A "rcx"
#define B "rdx"
#define OUT "r8"
#else
#define A "rdi"
#define B "rsi"
#define OUT "rdx"
#endif

#define LOOP(partial) \
    "1:\n\t" partial "\n\t" \
    "fnstsw ax\n\t" \
    "test ah, 4\n\t" \
    "jne 1b\n\t" \
    "fstp st(1)\n\t"

/* *out = fmodf(*a, *b) */
__attribute__((naked)) int rem_float(float *a, float *b, float *out) {
    __asm__(".intel_syntax noprefix\n\t"
            "fld dword ptr [" B "]\n\t"
            "fld dword ptr [" A "]\n\t"
            LOOP("fprem")
            "fstp dword ptr [" OUT "]\n\t"
            "xor eax, eax\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* *out = fmod(*a, *b) */
__attribute__((naked)) int rem_double(double *a, double *b, double *out) {
    __asm__(".intel_syntax noprefix\n\t"
            "fld qword ptr [" B "]\n\t"
            "fld qword ptr [" A "]\n\t"
            LOOP("fprem")
            "fstp qword ptr [" OUT "]\n\t"
            "xor eax, eax\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* *out = fmodl(*a, *b) */
__attribute__((naked)) int rem_long(long double *a, long double *b, long double *out) {
    __asm__(".intel_syntax noprefix\n\t"
            "fld tbyte ptr [" B "]\n\t"
            "fld tbyte ptr [" A "]\n\t"
            LOOP("fprem")
            "fstp tbyte ptr [" OUT "]\n\t"
            "xor eax, eax\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* *out = fmodf(*a, 1.0f) */
__attribute__((naked)) int frac_float(float *a, float *unused, float *out) {
    __asm__(".intel_syntax noprefix\n\t"
            "fld1\n\t"
            "fld dword ptr [" A "]\n\t"
            LOOP("fprem")
            "fstp dword ptr [" OUT "]\n\t"
            "xor eax, eax\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* *out = remainderf(*a, *b) */
__attribute__((naked)) int ieee_float(float *a, float *b, float *out) {
    __asm__(".intel_syntax noprefix\n\t"
            "fld dword ptr [" B "]\n\t"
            "fld dword ptr [" A "]\n\t"
            LOOP("fprem1")
            "fstp dword ptr [" OUT "]\n\t"
            "xor eax, eax\n\t"
            "ret\n\t"
            ".att_syntax");
}

void widen(const float *f, long double *out) { *out = *f; }

void narrow(const long double *p, double *out) { *out = (double)*p; }

void negate(const long double *p, long double *out) { *out = -*p; }

void magnitude(const long double *p, long double *out) { *out = __builtin_fabsl(*p); }

int greater(const long double *a, const long double *b) { return *a > *b; }

long double load(const long double *p) { return *p; }
int entry(void) { return 1; }
