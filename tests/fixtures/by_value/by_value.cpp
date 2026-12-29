// Structures passed by value on the stack (System V class MEMORY) and callees
// that take them by an address: in a loop, by an index, handed on, copied.
#define API extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))

struct Eight { int item[8]; };
struct Reals { float item[8]; };
struct Three { long a, b, c; };
struct Large { long item[40]; };

API void look(const void *);
API long measure(const void *, int);
API void fill(int *);

static NOINLINE int in_a_loop(Eight s, int k) {
    int r = 0;
    for (int i = 0; i < 8; i++) r += s.item[i] ^ k;
    return r;
}
static NOINLINE int at_an_index(Eight s, int i) { return s.item[i]; }
static NOINLINE float real_at_an_index(Reals s, long i, float k) { return s.item[i] * k; }
static NOINLINE long handed_on(Three s, int k) { look(&s); return measure(&s.b, k); }
static NOINLINE void copied(Large s, Large *to) { *to = s; }
static NOINLINE long direct(Three s) { return s.a * 3 + s.b * 5 + s.c; }
static NOINLINE int behind_six(int a, int b, int c, int d, int e, int f, Eight s) {
    int r = a + b * 2 + c * 3 + d * 5 + e * 7 + f;
    for (int i = 0; i < 8; i++) r += s.item[i];
    return r;
}
static NOINLINE int own_array(int k) {
    int own[8];
    fill(own);
    int r = 0;
    for (int i = 0; i < 8; i++) r += own[i] ^ k;
    return r;
}
static NOINLINE int own_aligned(int k) {
    alignas(64) int own[16];
    fill(own);
    int r = 0;
    for (int i = 0; i < 16; i++) r += own[i] ^ k;
    return r;
}
static NOINLINE int variable(int n, ...) {
    __builtin_va_list list;
    __builtin_va_start(list, n);
    int r = 0;
    while (n--) r += __builtin_va_arg(list, int);
    __builtin_va_end(list);
    return r;
}

API int pass_loop(const Eight *s, int k) { return in_a_loop(*s, k) + 1; }
API int pass_index(const Eight *s, int k) { return at_an_index(*s, k) + 1; }
API float pass_real(const Reals *s, long i, float k) { return real_at_an_index(*s, i, k) + 1; }
API long pass_handed(const Three *s, int k) { return handed_on(*s, k) + 1; }
API void pass_copied(const Large *s, Large *to) { copied(*s, to); to->item[0]++; }
API long pass_alone(const Three *s) { return direct(*s) + 1; }
API int pass_behind(int a, int b, int c, int d, int e, int f, const Eight *s) {
    return behind_six(a, b, c, d, e, f, *s) + 1;
}

API int none_own(int k) { return own_array(k) + 1; }
API int none_aligned(int k) { int t[4]; fill(t); return own_aligned(k) + t[1]; }
API int none_variable(int k) { int t[4]; fill(t); return variable(3, k, 5, 7) + t[1]; }
API int none_variable_behind(int k) { return variable(k, 1, 2, 3, 4, 5, 6, 7) + 1; }
