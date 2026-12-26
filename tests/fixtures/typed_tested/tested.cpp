// Accesses the program makes only to test something, where both ways of the
// test do the same for the text: what one of them did more is an argument the
// callee does not read. The load or the division still runs, and faults for a
// null pointer or a zero.
#ifdef _MSC_VER
#define NI static __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
#define KEEP(x)
#else
#define NI static __attribute__((noinline, noclone))
#define EX extern "C" __attribute__((visibility("default")))
// g++ asks a compiler barrier for a branch: it moves by condition otherwise.
#define KEEP(x) __asm__("" : "+r"(x))
#endif
typedef unsigned int u32;
typedef unsigned char byte;

struct Item {
    int key;
    int count;
    byte kind;
    Item *next;
};
int g_state;
volatile int g_ready;
// The second parameter is not read.
NI void act(int k, int) { g_state ^= k; }

EX void one_load(int k, int *p) {
    int z = 0;
    if (*p > 3) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void member_load(Item *i, int k) {
    int z = 0;
    if (i->count > k) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void second_load(int k, byte *q) {
    int z = 0;
    if (k > 1 && *q > 3) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void either_load(int k, int *p, int *q) {
    int z = 0;
    if (*p == k || *q == k) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void through_next(Item *i, int k) {
    int z = 0;
    if (i->next->key == k) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void divided(int k, int n) {
    int z = 0;
    if (k / n < 2) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void rest_of(u32 k, u32 n) {
    int z = 0;
    if (k != 5 && k % n == 2) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void by_ready(int k) {
    int z = 0;
    if (g_ready) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void nested(Item *i, int k, int *p) {
    int z = 0;
    if (i->count > k && *p == 2) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void each_time(int k, byte *q) {
    for (int i = 0; i < k; i++) {
        int z = 0;
        if (q[i] > 3) { z = i * 7; KEEP(z); }
        act(i, z);
    }
}
EX void before_store(int k, int *p) {
    int z = 0;
    if (*p > 3) { z = k * 7; KEEP(z); }
    *p = k;
    act(k, z);
}
EX int used_twice(int k, int *p) {
    int z = 0, v = *p;
    if (v > 3) { z = k * 7; KEEP(z); }
    act(k, z);
    return v;
}
EX void by_kind(Item *i, int k) {
    int z = 0;
    switch (i->kind) {
    case 0: z = k * 5; KEEP(z); break;
    case 1: z = k * 9; KEEP(z); break;
    case 2: z = k * 11; KEEP(z); break;
    case 3: z = k * 13; KEEP(z); break;
    case 4: z = k * 17; KEEP(z); break;
    }
    act(k, z);
}
// Nothing here can fault: no `if` is left.
EX void no_access(int k, int n) {
    int z = 0;
    if (k > n) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void by_constant(int k) {
    int z = 0;
    if (k / 7 == 2) { z = k * 7; KEEP(z); }
    act(k, z);
}
EX void own_memory(int k, int n) {
    volatile int own = n;
    int z = 0;
    if (own > 3) { z = k * 7; KEEP(z); }
    act(k, z);
}

// Nothing runs the call that takes the number: g++ does not know `never`,
// which the machine code sets to 0 just before. cl.exe leaves the call out.
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#define HIDDEN(x)
#else
#define HIDDEN(x) __asm__("" : "+r"(x))
#endif
float g_sum;
NI void put(Item *i, float value) { g_sum += value; i->count = (int)value; }
NI float scaled(float left, float right) { g_sum += left; return left * right; }
EX int skipped_call(Item *i, int k) {
    int never = 0;
    HIDDEN(never);
    if (never) put(i, 2.0f);
    act(k, 0);
    return k;
}
EX int skipped_before(Item *i, int k, void (*f)(int)) {
    int never = 0;
    HIDDEN(never);
    if (never) { put(i, 2.0f); k = 9; }
    f(k);
    return k;
}
EX float skipped_result(Item *i, float *p, int k) {
    int never = 0;
    HIDDEN(never);
    if (never) return scaled(p[1], 2.0f);
    act(k, 0);
    return *p * 3.0f;
}
// Here the calls run.
EX int made_calls(Item *i, int k, void (*f)(int)) {
    if (k > 3) { put(i, 2.0f); k = 9; }
    f(k);
    return k;
}
