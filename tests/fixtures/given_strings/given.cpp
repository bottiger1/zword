// Literals given to `char *` parameters, and stores into objects of the frame
// at places not known. See README.md.
typedef unsigned long long uint64;
#define EXPORT extern "C" __declspec(dllexport)

volatile int g_sink;
extern "C" int _fltused = 0;

__declspec(noinline) void put(const char *text, int n) { g_sink = text[0] + n; }
__declspec(noinline) int same(const char *a, const char *b) {
    while (*a && *a == *b) ++a, ++b;
    return *a == *b;
}
__declspec(noinline) int between(const char *from, const char *to) {
    int sum = 0;
    for (; from != to; ++from) sum += *from;
    return sum;
}
__declspec(noinline) const char *name_of(int n) { return n > g_sink ? "some name" : 0; }

EXPORT void short_literal(int n) { put("0", n); }
EXPORT void empty_literal(int n) { put("", n); }
EXPORT void no_character(int n) {
    const char *name = name_of(n);
    g_sink = same(name ? name : "", "other name");
}

// The end of a literal, which is where the next one starts.
static __forceinline int whole(const char *from, uint64 size) { return between(from, from + size); }
EXPORT int literal_end(int n) { return whole("seven c", sizeof "seven c") + n; }
EXPORT void after_the_end(int n) { put("7", n); }

// The end of an array, where a literal may start.
extern const char letters[4] = {'a', 'b', 'c', 'd'};
EXPORT int array_end(int n) { return between(letters, letters + 4) + n; }

// Compared with too.
EXPORT int compared(const char *name) {
    static const char *const none = "";
    return name == none || same(name, none);
}

// The byte before the literal is a number's.
EXPORT void after_a_number(float x, int n) {
    if (x > 1.7f) g_sink = 3;
    put("behind a number", n);
}

__declspec(noinline) void take(int *first, int count) { g_sink = first[count - 1]; }
__declspec(noinline) void fill(char *to, int n) { while (n--) to[n] = (char)g_sink; }

struct Pair { int a, b; };

// Which of two arrays is known when it runs; both are below the saves.
EXPORT int either(int n, int which) {
    int low[8], high[8];
    take(low, n);
    take(high, n);
    int *to = which ? low : high;
    to[n] = which;
    take(to, n);
    return low[0] + high[1] + g_sink;
}

// Ranked by an index read from memory.
EXPORT int ranked(const unsigned char *order, int n) {
    int rank[16];
    int *place[4] = {rank, rank + 4, rank + 8, rank + 12};
    take(rank, n);
    for (int i = 0; i < n; ++i) place[order[i] & 3][order[i + n]] = i;
    take(rank, n);
    return rank[3];
}

// An object in the home space of its register, above the return address.
EXPORT int by_value(Pair pair, int n) {
    ((char *)&pair)[n] = 1;
    take(&pair.a, n);
    return pair.b;
}
