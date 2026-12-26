// Members and pointers of integers whose type the debug information gives:
// where an `int` is read as it is, and where 32 bits wrap.
#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define X extern "C" __attribute__((visibility("default"), noinline))
#endif

enum Kind { KIND_NONE = -1, KIND_FIRST, KIND_LAST = 7 };
enum class Level : int { Low, High };
struct Buf {
    int grow, size;
    unsigned bits;
    Kind kind;
    Level level;
    float scale;
    int part : 5;
    bool on;
    volatile int seen;
};
struct Shot {
    char pad[8];
    int hits, tries;
    unsigned total;
    Buf buf;
};
int g_n, g_sum;

// An `int` converts to `float` by itself; the rest does not, or not alike.
X float rate(Shot *s, float k) { return ((float)s->hits / (float)s->tries - 0.1f) * k; }
X float whole(Shot *s, float k) { return ((float)s->total - 0.1f) * k; }
X float kind(Shot *s, float k) { return ((float)(int)s->buf.kind - 0.1f) * k; }
X float level(Shot *s, float k) { return ((float)(int)s->buf.level - 0.1f) * k; }

X void fill(Buf *b) {
    b->grow = g_n;
    b->size = g_n + 1;
    b->bits = 2;
    b->kind = (Kind)g_n;
    b->level = (Level)g_n;
    b->scale = (float)g_n;
    b->part = 1;
    b->on = g_n != 0;
    b->seen = 3;
}
X void use(int a) { g_n += a; }

// Members of a local given to variables: of their width, then wider.
X int local(int a) {
    Buf b;
    fill(&b);
    int n = b.grow;
    if (n >= 0) { use(n); n = b.size; }
    unsigned u = b.bits;
    if (u > 5) { use(a); u += a; }
    return n * 3 + u;
}
X int others(int a) {
    Buf b;
    fill(&b);
    int n = (int)b.kind;
    if (n < 4) { use(n); n += a; }
    int m = (int)b.level;
    if (m < 4) { use(m); m += a; }
    int s = b.seen;
    if (s < 4) { use(s); s += a; }
    return n ^ m ^ s;
}

// These wrap, whatever the sign of what they are stored to.
X int *product(int *p) { g_sum = (int)((unsigned)*p * 0x14a117b5u); return p; }
X int *element(int *p) { g_sum = (int)((unsigned)p[1] * 0x14a117b5u); return p; }
X int *square(int *p) { g_sum = (int)((unsigned)*p * (unsigned)*p); return p; }
X int *shifted(int *p) { g_sum = (int)((unsigned)*p << 7); return p; }
X int *negated(int *p) { g_sum = (int)(0u - (unsigned)*p); return p; }
X Shot *member(Shot *s) { g_sum = (int)((unsigned)s->hits * 0x14a117b5u); return s; }
