// Strings whose address is a value of its own: two arrays with the same
// characters are two objects, and no string literal is either of them.
#include <string.h>
#if defined(_MSC_VER)
#define X extern "C" __declspec(dllexport) __declspec(noinline)
#define KEEP static __declspec(noinline)
#else
#define X extern "C" __attribute__((visibility("default"), noinline))
#define KEEP static __attribute__((noinline))
#endif

static const char NONE[] = "none";
static const char ALSO_NONE[] = "none";
static const char EMPTY[] = "";

X int length(const char *text) {
    int sum = 0;
    for (; *text; text++) sum = sum * 31 + *text;
    return sum;
}
X int both(const char *a, const char *b) { return length(a) * 7 + length(b); }
KEEP const char *choose(int k) { return k > 2 ? NONE : ALSO_NONE; }

// Compared and passed.
X int tells_apart(int k) {
    const char *p = choose(k);
    if (p == NONE) return length(NONE) * 2 + 1;
    if (p == ALSO_NONE) return length(ALSO_NONE) * 3 + 2;
    return length(p);
}

// Compared in one place, a value in another.
X const char *replaces(int k, const char *other) {
    const char *p = choose(k);
    length(NONE);
    return p == NONE ? other : NONE;
}

// The comparison reads what the choice gave.
X int chosen(int k, const char *other) {
    const char *p = k > 5 ? NONE : other;
    return length(p) + (p == choose(k));
}

// A distance and an order are properties of the address too.
X long long distance(const char *p) { return length(NONE) + (p - NONE); }
X int above(const char *p) { return length(NONE) + (p > NONE); }

// What is stored is compared later.
X int stored(const char **slot, int k) {
    *slot = NONE;
    length("other");
    return *slot == choose(k);
}

// What a call gives back is compared with what it was given.
X const char *find(int k, const char *fallback) { return k > 5 ? "other" : fallback; }
X int missing(int k) {
    const char *p = find(k, NONE);
    return p == NONE ? 7 : length(p);
}

// What is compared was given to a call one round or one level earlier.
struct Machine { const char *state; int count; };
X void enter(Machine *m, const char *state) { m->state = state; m->count++; }
X int rounds(int k) {
    Machine m;
    enter(&m, k > 2 ? NONE : "first");
    int sum = 0;
    while (m.count < 9) {
        if (m.state == NONE) {
            sum += 3;
            enter(&m, "other");
        } else {
            enter(&m, NONE);
        }
    }
    return sum;
}
X int levels(const char *p, int k) {
    if (p == NONE) return k * 3 + 1;
    if (k <= 0) return 7;
    return levels(NONE, k - 1) * 5 + 2;
}

// The empty string as a mark, passed to a function whose prototype is known.
X int marked(const char *p, const char *q) {
    if (p == EMPTY) return 1;
    return strcmp(q, EMPTY) + 5;
}

// Nothing reads the address: the string.
X int plain(int k) { return both(k > 2 ? NONE : "second", "third"); }
