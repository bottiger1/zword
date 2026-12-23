/* Arguments a callee takes although a look at its name, or at the first
   instructions of it, says otherwise. */
#ifdef _MSC_VER
#define EX __declspec(dllexport)
#define NI __declspec(noinline) static
#else
#define EX __attribute__((visibility("default")))
#define NI __attribute__((noinline)) static
#endif

#ifdef _MSC_VER
int _fltused = 0;
#endif
volatile int state[16];

/* `leaf` writes no argument register but its own, and both compilers keep
   `third` in its register over the call. */
NI long long leaf(long long a) { return a * 3 + 1; }
NI long long late(long long n, double first, float second, float third) {
    long long sum = leaf(n + (first < 4.0));
    if (third < 1.0f) sum += 100;
    return sum * 3 + (second < 1.0f);
}
NI long long tested(long long n, double x) { return n + (x < 2.0); }
EX long long gives_late(double d, long long n, float f) {
    long long sum = tested(n, d) * 5;
    return late(sum, d, f * 2.0f, f) + sum;
}

/* `table` goes to a function of its own only after a chain of others. */
typedef struct { int v[8]; } Table;
NI int count3(int x) { state[0] += x; return x * state[1]; }
NI int count2(int x) { return count3(x + 1) + state[2]; }
NI int count1(int x) { return count2(x * 3) - state[3]; }
NI int element(const Table *table, int i) { return table->v[i & 7]; }
NI int prepare(int *self, int i, const Table *table) {
    self[0] = count1(i);
    return element(table, 2) + self[1];
}
EX int hands_table(int *self, int i, const Table *table) {
    int r = prepare(self, i, table);
    if (!r) return 0;
    self[3] = r;
    return element(table, 5) + r;
}

/* The program's own functions, with names a C library has too. */
#ifdef _MSC_VER
#define OWN __declspec(dllimport)
#else
#define OWN __attribute__((visibility("default"), noinline))
#endif
OWN float roundf(float x, int digits);
OWN double trunc(const double *v, double w);
OWN long atol(const char *text, long base);
EX float calls_roundf(float x, int d) { return roundf(x + 1.0f, d * 2) + 1.0f; }
EX double calls_trunc(const double *v, double w) { return trunc(v + 4, w * 2.0) + 1.0; }
EX long calls_atol(const char *text, long base) { return atol(text + 1, base * 2) + 1; }

/* `above` reads both numbers, in the AVX forms of the instructions where the
   compiler may use them. MSVC keeps 1.0 in XMM1 from the compare. */
#ifdef _MSC_VER
#define AVX
#else
#define AVX __attribute__((target("avx")))
#endif
AVX NI int above(float a, float b) { return a - b < 0.5f; }
AVX EX int calls_above(float x) {
    if (x > 1.0f) return 0;
    return above(x, 1.0f) + 1;
}

/* A body of more than 64 blocks reads `last` at its end only. */
#define STEP(i) if (p[i] & n) state[(i) & 15] += (i);
#define STEPS(i) STEP(i) STEP(i + 1) STEP(i + 2) STEP(i + 3) STEP(i + 4) \
    STEP(i + 5) STEP(i + 6) STEP(i + 7) STEP(i + 8) STEP(i + 9)
NI long long many(const long long *p, long long n, long long last) {
    STEPS(0) STEPS(10) STEPS(20) STEPS(30) STEPS(40) STEPS(50) STEPS(60) STEPS(70)
    return last + n;
}
EX long long calls_many(const long long *p, long long n, long long last) {
    return many(p, n * 2, last) + 1;
}

/* MSVC keeps `block` in RDX, which `error` does not take: it is no argument,
   and `handle` has one parameter. */
static int errors;
NI int *error(void) { errors++; return &errors; }
const signed char *volatile blocks[4];
NI int handle(int number) {
    if (number >= 0 && number < state[1]) {
        const signed char *block = blocks[number >> 6];
        if (block[number & 63] & 1) return block[(number & 63) + 64];
    }
    *error() = 9;
    return -1;
}
EX int calls_handle(int number) { return handle(number + 1) + 1; }
