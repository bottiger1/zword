#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport) __declspec(noinline)
#define NEVER __assume(0)
#define LIKELY(x) (x)
#else
#define X extern "C" __attribute__((visibility("default"), noinline))
#define NEVER __builtin_unreachable()
#define LIKELY(x) __builtin_expect(x, 1)
#endif
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif

// Elements of 16 bytes: MSVC writes the first and copies it over the rest,
// `rep movsq` with a destination 16 bytes past its source.
struct Four { float f[4]; };
X void filled(Four *p, Four v, int from, int n) {
    for (int i = from; i < n; i++) p[i] = v;
}

#ifdef _MSC_VER
// The instruction itself: the first byte over the next `n`, an element down
// (each is read before it is written), and between unrelated objects.
extern "C" void __movsb(unsigned char *, const unsigned char *, unsigned long long);
extern "C" void __movsq(unsigned long long *, const unsigned long long *, unsigned long long);
#pragma intrinsic(__movsb, __movsq)
X void smeared(unsigned char *p, unsigned long long n) { __movsb(p + 1, p, n); }
X void lowered(unsigned long long *p, unsigned long long n) { __movsq(p, p + 1, n); }
#endif

// A block copy between two objects: `memcpy`, whatever instructions it takes.
struct Block { long long a[40]; };
X void copied(Block *to, const Block *from) { *to = *from; }

// Between the one bounds check and the jump lies the code every case shares.
X float far_switch(int k, const float *m, float *o) {
    float r = o[6];
    if (LIKELY((unsigned)k <= 7)) {
        float a = m[0] * m[5] - m[1] * m[4], b = m[0] * m[6] - m[2] * m[4];
        float c = m[0] * m[7] - m[3] * m[4], d = m[1] * m[6] - m[2] * m[5];
        float e = m[1] * m[7] - m[3] * m[5], f = m[2] * m[7] - m[3] * m[6];
        o[0] = a; o[1] = b; o[2] = c; o[3] = d; o[4] = e; o[5] = f;
        switch (k) {
        case 0: r = a + b; o[8] = r; break;
        case 1: r = b * c; o[9] = r; break;
        case 2: r = c - d; o[10] = r; break;
        case 3: r = d * e; o[11] = r; break;
        case 4: r = e + f; o[12] = r; break;
        case 5: r = f * a; o[13] = r; break;
        case 6: r = a * c; o[14] = r; break;
        case 7: r = b - f; o[15] = r; break;
        default: NEVER;
        }
    }
    o[7] = r;
    return r;
}

// The address of a literal compared with a pointer, and the same literal
// passed to a function that compares the characters.
X int differ(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return *a - *b;
}
static inline bool same(const char *a, const char *b) { return a == b || differ(a, b) == 0; }
X int command(const char *name) {
    if (same(name, "first command")) return 11;
    if (same("second command", name)) return 22;
    return 33;
}

// Pointers to literals: a table code may write, one it may not, and a number
// after them.
extern const char *writable_names[3];
const char *writable_names[3] = {"alpha text", "beta text", "gamma text"};
extern const char *const constant_names[3];
const char *const constant_names[3] = {"delta text", "epsilon text", "zeta text"};
extern long long after[2];
long long after[2] = {5, 6};
X const char *writable_name(int i) { return writable_names[i]; }
X const char *constant_name(int i) { return constant_names[i]; }
X const char *second_name() { return writable_names[1]; }
X void rename(int i, const char *to) { writable_names[i] = to; }
X long long numbers(int i) { return after[i]++; }
