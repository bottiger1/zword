// Parameters of 32 bits the compiler adds as whole registers, and ones of 64
// bits whose low half is read the same way.

typedef unsigned long long u64;
typedef unsigned int u32;
typedef unsigned short u16;
typedef unsigned char u8;

#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)
#define APART static __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default"), noinline, noclone, noipa))
#define DATA extern "C" __attribute__((visibility("default")))
#define APART static __attribute__((noinline, noclone))
#endif

DATA volatile u32 seen = 0;
DATA int (*volatile outside)(u64) = 0;

// 32 bits, by the sum that is kept.
API int scaled(int a, int b) { return a + b * 4; }
API int turned(int a, int b) { return (a ^ -1) + b; }
API u32 shifted(u32 a, u32 b) { return (a + b) >> 12; }

// 64 bits: a bit above the low 32 is needed.
API u64 scaled_whole(u64 a, u64 b) { return a + b * 4; }
API u32 shifted_whole(u64 a, u64 b) { return (u32)((a + b) >> 12); }
API u32 halves(u64 a, u32 b) { return (u32)(a >> 32) + (u32)(a + b * 4); }
API u32 also_compared(u64 a, u64 b) { return a == b ? 7 : (u32)(a + b * 4); }
API u32 also_stored(u64 a, int b, u64 *out) {
    *out = a;
    return (u32)a + b * 4;
}
API u64 packed(u32 low, u32 high) { return low | (u64)high << 32; }

// The low half of the difference of two pointers.
API u32 distance(const char *begin, const char *end, u32 *out) {
    u32 length = (u32)(end - begin);
    *out = length;
    return length * 2 + 1;
}

// Handed on: what the callee takes of it decides.
APART int takes_words(int a, int b) {
    seen = 1;
    return a + b * 8;
}
APART u64 takes_whole(u64 a, u64 b) {
    seen = 2;
    return a + b * 8;
}
APART u64 deeper(u64 a, u64 b) {
    seen = 3;
    return takes_whole(a, b) + 1;
}
APART int same_words(int a, int b) {
    seen = 4;
    return takes_words(a, b) + 1;
}
APART u64 again(u64 a, int n) {
    seen = (u32)(a + n * 4);
    return n > 0 ? again(a, n - 1) + 1 : a >> 40;
}

API int hands_words(int a, int b) {
    seen = (u32)(a + b * 4);
    return takes_words(a, b) + 1;
}
API int hands_through(int a, int b) {
    seen = (u32)(a + b * 4);
    return same_words(a, b) + 1;
}
API int only_hands(int a, int b) { return takes_words(a, b) + 1; }
API int hands_joined(int a, int b) {
    seen = (u32)(a + b * 4);
    if (b > 100)
        a = (int)seen;
    return takes_words(a, 3) + 1;
}
API u64 hands_whole(u64 a, u64 b) {
    seen = (u32)(a + b * 4);
    return takes_whole(a, b) + 1;
}
API u64 hands_deeper(u64 a, u64 b) {
    seen = (u32)(a + b * 4);
    return deeper(a, b) + 1;
}
API u64 hands_again(u64 a, int n) {
    seen = (u32)(a + n * 4);
    return again(a, n) + 1;
}
API int hands_outside(u64 a, int b) {
    seen = (u32)(a + b * 4);
    return outside(a) + 1;
}

// System V: the second word of the result is the third argument.
struct Pair {
    u64 first, second;
};
APART Pair beside(int a, int b, u64 c) {
    seen = 5;
    Pair pair = {(u64)(a + b * 4), c};
    return pair;
}
API u64 hands_pair(int a, int b, u64 c) {
    seen = (u32)(c + b * 4);
    Pair pair = beside(a, b, c);
    return pair.first ^ pair.second;
}

// Parameters shorter than 32 bits, which cl's callers do not extend.
APART int byte_on(u8 a, int b) { return takes_words(a, b) + takes_words(b, a); }
API int hands_byte(u8 a, int b) { return byte_on(a, b) + 1; }
APART int chosen(u8 a, int b) {
    switch (a & 7) {
    case 1:
        return b * 3;
    case 3:
        return b ^ 5;
    case 4:
        return b + 9;
    }
    return b;
}
API int hands_chosen(u8 a, int b) { return chosen(a, b) + 1; }
APART int looped(u16 a, int b) {
    u32 s = 0;
    for (int i = 0; i < (b & 7); i++)
        s += ~((u32)a >> 1) ^ s;
    return a * 7 + s * 8;
}
API int hands_looped(u16 a, int b) { return looped(a, b) + 1; }
