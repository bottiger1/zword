// Numbers that equal addresses of the image's own data, and addresses of it.
// `table` covers the numbers below in every image `build.sh` makes: 0x15678
// in the relocatable ones, 0x415678 in the ones loaded at a fixed address.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#endif
#if defined(_MSC_VER) || defined(FIXED)
#define HERE
#else
#define HERE __attribute__((visibility("hidden")))
#endif
#ifdef FIXED
#define NUMBER 0x415678
#else
#define NUMBER 0x15678
#endif

extern "C" {
HERE extern unsigned table[0x10000];
unsigned table[0x10000];
}

typedef unsigned long long u64;

// A number added to a value.
API u64 added(u64 x) { return x + NUMBER; }
// One handed to a call, compared and returned.
API u64 taken(u64 a, u64 b) { return a * 7 ^ b; }
API u64 passed(u64 x) { return taken(NUMBER, x) + 1; }
API int limit(u64 x) { return x > NUMBER ? 2 : 5; }
API u64 chosen(int x) { return x ? NUMBER : 9; }
// One stored to memory.
API void stored(u64 *p) { p[0] = NUMBER; p[1] = 8; }

// Addresses: a member of the table handed on, stored twice (the compiler
// may join the two into a vector) and read from.
API void keep(unsigned **p) { p[0] = &table[0x100]; p[1] = &table[0x200]; }
API u64 passed_address(u64 x) { return taken((u64)&table[0x300], x) + 1; }
API unsigned read_table(unsigned i) { return table[i & 0xff] + table[5]; }
