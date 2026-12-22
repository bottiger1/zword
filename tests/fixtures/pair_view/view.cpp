// Two builds of one library: OLD without -DNEW, the other with it.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif
static volatile int sink;
struct Item { int a, b, c, d; Item *next; };

API NI int note(const char *text, int level) { sink = text[level & 1]; return sink + level; }
API NI int join(int left, int right) { sink = left * 3; sink = right; return sink ^ left; }
API NI int look(Item *item, int at) { sink = at; return item->a + at; }

#ifdef NEW
// Code and data only this build has: everything after them moves.
API int first_table[64] = {7, 7, 7};
API NI int allowed(int who) { sink = who * 11; return sink > 40; }
API int unrelated(int x) { for (int i = 0; i < x; i++) sink = first_table[i & 63]; return allowed(x); }
#endif

// The same source in both builds.
API int same_text(Item *item, int level) {
    int got = note("settings are kept in %s", level);
    item->b = got;
    return join(got, level);
}

// One statement more at the start: the rest is numbered otherwise.
API int one_more(Item *item, int count, int level) {
#ifdef NEW
    int extra = look(item, 77);
    item->d = extra;
#endif
    int one = look(item, count);
    int two = join(one, level);
    int three = join(two, one);
    for (int i = 0; i < three; i++) {
        int four = join(i, two);
        if (four > one) item->b = four;
        else item->c = look(item, four);
    }
    return join(three, two);
}

// The two arguments exchanged, among the same moved numbers.
API int exchanged(Item *item, int count, int level) {
    int one = look(item, count);
    int two = join(one, level);
#ifdef NEW
    int three = join(one, two);
#else
    int three = join(two, one);
#endif
    item->b = three;
    return join(three, 5);
}

// A call of a function the old build has not, and another message.
API int gated(Item *item, int who) {
#ifdef NEW
    if (!allowed(who)) return note("only the owner may do this", who);
#else
    if (who < 3) return note("not possible here", who);
#endif
    item->a = who;
    return look(item, who);
}

// A table with rows added at its start: what the function names moved with
// them, and only the constant it stores is another.
#ifdef NEW
#define ROW 4
#define COUNT 44
#else
#define ROW 0
#define COUNT 40
#endif
static int rows[COUNT] = {1, 2, 3};
API int row(int at) { return rows[at]; }
API void fill(int value) {
    rows[ROW + 5] = value;
    rows[ROW + 17] = value + 1;
    rows[ROW + 26] = value * 3;
    rows[ROW + 38] = COUNT;
}
