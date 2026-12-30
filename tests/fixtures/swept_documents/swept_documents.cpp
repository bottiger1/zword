// Functions whose origin documents depend on what the image holds: constants
// in read-only sections, addresses of data and strings, format strings.
// NEWER changes `scale` and `score`, nothing else.
#ifdef _MSC_VER
#define SHOWN extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define SHOWN extern "C" __attribute__((noinline))
#endif
#ifdef NEWER
#define FACTOR 3.5f
#define POINTS 7
#else
#define FACTOR 2.5f
#define POINTS 5
#endif

struct Item {
    int kind, count;
    float x, y;
    const char *name;
};
extern "C" {
Item pool[8];
int table[16];
int said;
}

SHOWN int say(const char *format, ...) { return said += format[0]; }
SHOWN float scale(float value) { return value * FACTOR + 1.25f; }
SHOWN double size(double value) { return value < 0.0 ? -value : value * 3.75; }
SHOWN void widen(float *to, const float *from) {
    for (int i = 0; i < 4; ++i) to[i] = from[i] * 0.5f + 1.0f;
}
SHOWN int score(int hits) { return hits * POINTS + table[hits & 15]; }
SHOWN int name_item(int at) {
    pool[at].kind = at;
    pool[at].name = "item";
    return pool[at].count;
}
SHOWN void first() {
    pool[0].kind = 1;
    pool[0].count = 2;
    pool[0].x = 1.0f;
    pool[0].y = 0.5f;
}
SHOWN int report(int a, int b) { return say("%d of %d\n", a, b) + say("done\n"); }
SHOWN const char *label(int kind) { return kind == 1 ? "one" : kind == 2 ? "two" : "many"; }
SHOWN bool is_third(Item *item) { return item == &pool[3]; }
SHOWN Item *find(int kind) {
    for (Item *item = pool; item != pool + 8; ++item)
        if (item->kind == kind) return item;
    return nullptr;
}
SHOWN int all(int n) {
    first();
    widen(&pool[1].x, &pool[2].x);
    return report(n, name_item(n)) + score(n) + (int)scale((float)n) + (int)size(n) +
           label(n)[0] + is_third(find(n));
}
