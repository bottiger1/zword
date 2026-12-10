/* Integer division for the division fixture (see README.md): what
   compilers emit for `/` and `%`, and one full-width DIV that C cannot
   express. */

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

typedef unsigned long long u64;
typedef long long i64;

/* xor edx, edx; div */
__attribute__((noinline)) unsigned bucket(unsigned h, unsigned n) { return h % n; }
/* cdq; idiv */
__attribute__((noinline)) int ratio(int a, int b) { return a / b; }
/* both results of one cdq; idiv */
__attribute__((noinline)) int split(int a, int b, int *rest) {
    *rest = a % b;
    return a / b;
}
/* xor edx, edx; div (64-bit) */
__attribute__((noinline)) u64 bucket64(u64 h, u64 n) { return h % n; }
/* cqo; idiv */
__attribute__((noinline)) i64 ratio64(i64 a, i64 b) { return a / b; }
/* Division by constants (multiply-high forms). */
__attribute__((noinline)) int to_minutes(int s) { return s / 60; }
__attribute__((noinline)) unsigned last_digit(unsigned v) { return v % 10; }
__attribute__((noinline)) unsigned per_week(unsigned d) { return d / 7; }
__attribute__((noinline)) i64 half(i64 v) { return v / 2; }
__attribute__((noinline)) int eighth(int v) { return v / 8; }
__attribute__((noinline)) u64 per_kilo(u64 v) { return v / 1000; }
__attribute__((noinline)) u64 mod_prime(u64 v) { return v % 1000000007; }
__attribute__((noinline)) i64 per_day(i64 s) { return s / 86400; }
__attribute__((noinline)) int rem_week(int d) { return d % 7; }
__attribute__((noinline)) unsigned per_hundred(unsigned v) { return v / 100; }
/* 64x64 -> 128 multiply, high half only */
__attribute__((noinline)) u64 mulhi(u64 a, u64 b) { return (u64)(((unsigned __int128)a * b) >> 64); }
/* An element count times 24 bytes, all ones when the product overflows
   (MUL's overflow flag, as for `new T[n]`). */
__attribute__((noinline)) u64 checked_bytes(u64 n) {
    u64 bytes;
    return __builtin_mul_overflow(n, 24, &bytes) ? ~(u64)0 : bytes;
}

/* RDX:RAX divided by RCX with RDX an argument: no C operator. */
#if defined(_WIN32)
__asm__(".text\n.p2align 4\nwide_div:\n  mov %rcx, %rax\n  mov %r8, %rcx\n  div %rcx\n  ret\n");
#else
__asm__(".text\n.p2align 4\nwide_div:\n  mov %rdi, %rax\n  mov %rdx, %rcx\n  mov %rsi, %rdx\n  div %rcx\n  ret\n");
#endif
u64 wide_div(u64 low, u64 high, u64 divisor);

EXPORT u64 entry(u64 a, u64 b, int *rest) {
    return bucket((unsigned)a, (unsigned)b) + (u64)ratio((int)a, (int)b) +
           (u64)split((int)a, (int)b, rest) + bucket64(a, b) + (u64)ratio64((i64)a, (i64)b) +
           (u64)to_minutes((int)a) + last_digit((unsigned)a) + per_week((unsigned)b) +
           (u64)half((i64)a) + (u64)eighth((int)a) + per_kilo(a) + mod_prime(b) +
           (u64)per_day((i64)a) + (u64)rem_week((int)b) + per_hundred((unsigned)a) + mulhi(a, b) +
           wide_div(a, b, a | 1) + checked_bytes(b);
}
