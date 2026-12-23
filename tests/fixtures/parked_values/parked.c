/* Values a compiler keeps in the frame for want of a register, saves of
   preserved registers beside arrays the code indexes, and slots that look like
   either but hold what something else wrote. Built by GCC 13 and MSVC cl at
   -O2 and without optimisation (build.sh). */
#include <setjmp.h>
#include <stddef.h>
#include <stdint.h>
#ifdef _MSC_VER
#include <malloc.h>
#define API __declspec(dllexport) __declspec(noinline)
#else
#define alloca __builtin_alloca
#define API __attribute__((visibility("default"), noinline))
#endif

typedef void (*fill_fn)(float *, const float *);
typedef float (*call_fn)(float);

/* The products of two 3 by 3 matrices, all read before the first is written:
   more numbers than registers. */
API void product(float *o, const float *a, const float *b) {
    float a0 = a[0], a1 = a[1], a2 = a[2], a3 = a[4], a4 = a[5], a5 = a[6], a6 = a[8], a7 = a[9],
          a8 = a[10];
    float b0 = b[0], b1 = b[1], b2 = b[2], b3 = b[4], b4 = b[5], b5 = b[6], b6 = b[8], b7 = b[9],
          b8 = b[10];
    o[0] = a0 * b0 + a1 * b3 + a2 * b6;
    o[1] = a0 * b1 + a1 * b4 + a2 * b7;
    o[2] = a0 * b2 + a1 * b5 + a2 * b8;
    o[4] = a3 * b0 + a4 * b3 + a5 * b6;
    o[5] = a3 * b1 + a4 * b4 + a5 * b7;
    o[6] = a3 * b2 + a4 * b5 + a5 * b8;
    o[8] = a6 * b0 + a7 * b3 + a8 * b6;
    o[9] = a6 * b1 + a7 * b4 + a8 * b7;
    o[10] = a6 * b2 + a7 * b5 + a8 * b8;
}

/* The same into an array handed to a call: the slots lie below its address. */
API float product_handed(const float *a, const float *b, fill_fn use) {
    float o[12], result[4];
    float a0 = a[0], a1 = a[1], a2 = a[2], a3 = a[4], a4 = a[5], a5 = a[6], a6 = a[8], a7 = a[9],
          a8 = a[10];
    float b0 = b[0], b1 = b[1], b2 = b[2], b3 = b[4], b4 = b[5], b5 = b[6], b6 = b[8], b7 = b[9],
          b8 = b[10];
    o[0] = a0 * b0 + a1 * b3 + a2 * b6;
    o[1] = a0 * b1 + a1 * b4 + a2 * b7;
    o[2] = a0 * b2 + a1 * b5 + a2 * b8;
    o[3] = 0;
    o[4] = a3 * b0 + a4 * b3 + a5 * b6;
    o[5] = a3 * b1 + a4 * b4 + a5 * b7;
    o[6] = a3 * b2 + a4 * b5 + a5 * b8;
    o[7] = 0;
    o[8] = a6 * b0 + a7 * b3 + a8 * b6;
    o[9] = a6 * b1 + a7 * b4 + a8 * b7;
    o[10] = a6 * b2 + a7 * b5 + a8 * b8;
    o[11] = 0;
    use(result, o);
    return result[0] * result[1] + result[2];
}

/* The callee may change the slot it is handed. */
API float changed_by_callee(float x, void (*set)(float *)) {
    float v = x * 2.0f;
    float before = v + 1.0f;
    set(&v);
    return before * v;
}

/* The callee may step down from the member it is handed. */
API float changed_below(float x, float y, void (*set)(float *)) {
    volatile struct { float first, second; } pair;
    pair.first = x * 2.0f;
    pair.second = y;
    set((float *)&pair.second);
    return pair.first;
}

/* Any element may be the one written. */
API int changed_by_index(int a, unsigned i, int x) {
    volatile int v[4];
    v[0] = a * 3;
    v[1] = a;
    v[2] = a;
    v[3] = a;
    v[i & 3] = x;
    return v[0];
}

/* One path writes the slot again. */
API int changed_on_a_path(int a, int b, int c) {
    volatile int v = a * 3;
    if (c > 3)
        v = b * 5;
    return v;
}

/* One byte of the slot is written again. */
API int changed_in_part(int a, int b) {
    volatile union { int whole; unsigned char part[4]; } u;
    u.whole = a * 3;
    u.part[1] = (unsigned char)b;
    return u.whole;
}

/* A local changed after setjmp has the new value at the second return. */
jmp_buf place;
API int changed_before_longjmp(int a, void (*may_jump)(void)) {
    volatile int v = a * 3;
    if (setjmp(place))
        return v;
    v = a * 5;
    may_jump();
    return 0;
}

#ifdef _MSC_VER
/* The handler reads what the guarded code wrote last. */
API int read_by_handler(int a, void (*may_fault)(void)) {
    volatile int v = a * 3;
    __try {
        may_fault();
        v = a * 5;
        may_fault();
    } __except (1) {
        return v;
    }
    return v + 1;
}
#endif

/* Registers saved beside an array walked by a pointer. */
API int saved_beside_array(const int *a, int n, int (*f)(int)) {
    int seen[16], i, sum = 0, last = 0, low = 0;
    for (i = 0; i < 16; i++)
        seen[i] = f(i + n);
    for (i = 0; i < 16; i++) {
        sum += seen[(a[i] + last) & 15];
        last = f(sum);
        low ^= last + a[i & n];
    }
    return sum + last * low;
}

/* A computed allocation below an object of known size. */
API int allocated(int n, void (*fill)(int *, int), void (*use)(char *, int *)) {
    int head[4];
    char *room;
    fill(head, n);
    room = (char *)alloca((size_t)(n & 0xff) + 1);
    use(room, head);
    return room[head[1] & 0xf & n] + head[2];
}

API int seven(int a, int b, int c, int d, int e, int f, int g) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f + 17 * g;
}
/* The seventh argument is given back by a pop. */
API int pops_argument(int a, int b, int c, int d) {
    return seven(a, b, c, d, a ^ b, c ^ d, d) + 1;
}

/* Objects of eight bytes: MSVC passes and returns them in a register and keeps
   them in the home space, where an index reaches them. */
#ifdef _MSC_VER
#define INNER static __declspec(noinline)
#else
#define INNER static __attribute__((noinline))
#endif
typedef struct { int v[2]; } pair;
typedef union { long long whole; unsigned char part[8]; } bytes;
INNER pair make_pair(int a, int b) {
    pair p;
    p.v[0] = a + 1;
    p.v[1] = b * 2;
    return p;
}
INNER int read_pair(pair p) { return p.v[0] * 5 + p.v[1]; }
INNER long long mixed(int a, int b) { return a * 0x100000003ll ^ b; }

/* The callee is passed what the indexed store left. */
API int pair_written_by_index(int a, int k, int n) {
    pair p = make_pair(k, a);
    p.v[k & 1] = n;
    return read_pair(p);
}
/* The indexed load reads what the callee returned. */
API int pair_read_by_index(int a, int k, int n) {
    volatile bytes b;
    long long whole;
    b.whole = mixed(a, n);
    whole = b.whole;
    return b.part[k & 7] + (int)(whole >> 32);
}
/* The same in a loop, whose steps are the index. */
API int pair_walked(int a, int k, int n) {
    pair p = make_pair(k, a);
    int i;
    for (i = k & 1; i < 2; i++)
        p.v[i] = p.v[i] * n + i;
    return read_pair(p);
}
