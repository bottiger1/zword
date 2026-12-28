// Stores at unknown places of the frame. See README.md.
typedef unsigned long long uint64;
#ifdef _MSC_VER
#include <intrin.h>
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#define FRAME ((void **)_AddressOfReturnAddress())
#else
#define EXPORT extern "C"
#define NOINLINE __attribute__((noipa))
#define FRAME ((void **)__builtin_frame_address(0))
#endif

volatile int g_sink;
void *volatile g_seen;

NOINLINE void take(void *first) { g_seen = first; }

// Which of two arrays is known when it runs.
EXPORT int either(int n, int which) {
    int low[8], high[8];
    take(low);
    take(high);
    int *to = which ? low : high;
    to[n] = which;
    take(to);
    return low[0] + high[1] + g_sink;
}

// Through pointers kept in the frame.
EXPORT int ranked(const unsigned char *order, int n) {
    int rank[16];
    int *place[4] = {rank, rank + 4, rank + 8, rank + 12};
    rank[0] = rank[4] = rank[8] = rank[12] = n;
    take(rank);
    for (int i = 0; i < n; ++i) place[order[i] & 3][order[i + n]] = i;
    take(rank);
    return rank[3];
}

// The address of the return address or of the saves, in one form or another.
EXPORT int halves(long long n, void *value, int which) {
    void *local[4];
    volatile unsigned half[2];
    take(local);
    uint64 frame = (uint64)FRAME;
    half[0] = (unsigned)frame;
    half[1] = (unsigned)(frame >> 32);
    void **to = which ? local : (void **)((uint64)half[1] << 32 | half[0]);
    to[n] = value;
    take(local);
    return g_sink;
}
EXPORT int bytes(long long n, void *value, int which) {
    void *local[4];
    volatile unsigned char byte[8];
    take(local);
    for (int i = 0; i < 8; ++i) byte[i] = (unsigned char)((uint64)FRAME >> 8 * i);
    uint64 frame = 0;
    for (int i = 7; i >= 0; --i) frame = frame << 8 | byte[i];
    void **to = which ? local : (void **)frame;
    to[n] = value;
    take(local);
    return g_sink;
}
EXPORT int low_half(long long n, void *value, int which) {
    void *local[4];
    volatile unsigned low;
    take(local);
    low = (unsigned)(uint64)FRAME;
    int distance = (int)(low - (unsigned)(uint64)local);
    void **to = (void **)((char *)local + (which ? 0 : distance));
    to[n] = value;
    take(local);
    return g_sink;
}
EXPORT int one_above(long long n, void *value) {
    FRAME[n + 1] = value;
    return g_sink;
}

struct Pair { int a, b; };

// An object above the return address, which looks the same.
EXPORT int by_value(Pair pair, int n) {
    ((char *)&pair)[n] = 1;
    take(&pair.a);
    return pair.b;
}
