// Quotients and rests of an int read as an u32: -1 / 10 is 0, and
// 0xffffffff / 10 is 429496729. Every other read is of the int, so that the
// variable is one, and no function has a quotient of two ints.
#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define X extern "C" __attribute__((visibility("default"), noinline))
#endif
typedef unsigned u32;

#define READ(name, from, to, at) int name = p[from]; p[from] = 0; p[to] = name >> 1; if (name < 5) p[at] = 1;

// By a constant (a product and a shift), in each place a value has.
X u32 returned(int *p) { READ(x, 7, 0, 3) return (u32)x / 10; }
X u32 rest(int *p) { READ(x, 7, 0, 3) return (u32)x % 10 * 4; }
X u32 added(int *p) { READ(x, 7, 0, 3) return (u32)x / 10 + p[2]; }
X u32 taken(int *p) { READ(x, 7, 0, 3) return p[2] - (u32)x / 7; }
X u32 masked(int *p) { READ(x, 7, 0, 3) return ((u32)x / 10) & 255; }
X u32 indexed(int *p) { READ(x, 7, 0, 3) return p[(u32)x % 50u]; }
X int compared(int *p) { READ(x, 7, 0, 3) return (u32)x / 10 < (u32)p[2]; }
X void stored(int *p) { READ(x, 7, 0, 3) p[5] = (int)((u32)x / 10); }
X u32 repeated(int *p) {
    READ(x, 7, 0, 3)
    for (int i = 0; i < 3; i++) {
        p[8 + i] = x >> 1;
        if (x < 9) p[12 + i] = 1;
        x = (int)((u32)x / 10 + 1);
    }
    return (u32)x;
}
// By another number (`div`): one that is an int as well, and one that is none.
X u32 of_two(int *p) { READ(x, 7, 0, 3) READ(y, 8, 1, 4) return (u32)x / (u32)y; }
X u32 rest_of_two(int *p) { READ(x, 7, 0, 3) READ(y, 8, 1, 4) return (u32)x % (u32)y; }
X u32 by_unsigned(int *p, u32 k) { READ(x, 7, 0, 3) return (u32)x / k + p[2]; }
X u32 by_member(int *p) { READ(x, 7, 0, 3) return (u32)x / (u32)p[2]; }
// The debug information says that both members are ints.
struct Row { int value, count, half, small; };
X u32 of_row(Row *row) {
    int x = row->value;
    row->value = 0;
    row->half = x >> 1;
    if (x < 5) row->small = 1;
    return (u32)x / (u32)row->count;
}
// The debug information declares these ints too, `c` also where the whole of
// its register is given on.
struct Kinds { const unsigned short *of; int longest; };
extern const unsigned short *(*usual)();
const unsigned short *(*usual)();
X int slow_kind(const int c, const int mask, Kinds *kinds) {
    return kinds->longest + c % 8 + mask;
}
X int kind(const int c, const int mask, Kinds *kinds) {
    if (kinds == 0) {
        const unsigned short *own = usual();
        return (u32)(c + 1) <= 256 ? own[c] & mask : 0;
    }
    if ((u32)(c + 1) <= 256) return kinds->of[c] & mask;
    if (kinds->longest <= 1) return 0;
    return slow_kind(c, mask, kinds);
}
