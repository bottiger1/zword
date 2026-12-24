// Addresses one past an object, which are where the next object starts, and
// two objects of one name in one function. Built by MSVC
// (pdb/ends_O2.dll) and GCC (dwarf/ends_gcc_O2.so, dwarf/ends_gcc_syms.so);
// see the README of each directory.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define APART __declspec(noinline)
#else
#define API extern "C" __attribute__((noipa, visibility("default")))
#define APART __attribute__((noipa))
#endif

struct Six {
    int items[6];
    int *begin() { return items; }
    int *end() { return items + 6; }
};
struct Row {
    int count;
    const char *names[3];
};
struct Pair {
    int x, y;
};
struct Range {
    int *from, *to;
};
struct Meter {
    int low, high;
    APART int span();
};
int Meter::span() { return high - low; }

Six tab = {{5, 3, 1, 4, 2, 6}};
int limit = 7;
int other = 8;
int spare = 9;
Row row = {3, {"b", "a", "c"}};
const char *title = "t";
Pair one = {1, 2};
Pair two = {3, 4};
int front[4] = {1, 2, 3, 4};
int back[10] = {5, 6, 7, 8};
Range range = {tab.items, tab.items};
Meter gauge = {1, 5};
Meter meter = {2, 9};
int *kept = &limit;

APART int total(const int *at, const int *end) {
    int sum = 0;
    for (; at != end; ++at) sum = sum * 3 + *at;
    return sum;
}
APART int heads(const char **at, const char **end) {
    int sum = 0;
    for (; at != end; ++at) sum = sum * 3 + **at;
    return sum;
}

// The end is where another object starts.
API int tab_total(void) { return total(tab.begin(), tab.end()); }
API int *tab_end(void) { return tab.end(); }
API int row_heads(void) { return heads(row.names, row.names + 3); }
API Pair *pair_end(void) { return &one + 1; }
API void set_range(void) {
    range.from = tab.begin();
    range.to = tab.end();
}
// One number, from its address to its end.
API int one_number(void) { return total(&limit, &limit + 1); }
// Nothing says the number in front is meant.
API int *spare_at(void) { return &spare; }
// The object of a member function. No `Range` ends with a `Meter`; the end
// of `gauge` is one behind a `Meter`.
API int gauge_span(void) { return gauge.span(); }
API int meter_span(void) { return meter.span(); }
// One before the first is in the array in front.
API int *before_back(void) { return back - 1; }
API int is_before(int *at) { return at == back - 1; }
// The element is read: it is that of the array in front.
API int last_front(void) { return front[3]; }

// Three variables of the name one function has.
static inline int step_a(void) { static int steps; return ++steps; }
static inline int step_b(void) { static int steps; return steps += 5; }
int steps_2 = 3;
API int all_steps(void) { return step_a() * step_b() + ++steps_2; }

int level = 1;
API int own_level(void) { static int level = 5; return level += 2; }
API int file_level(void) { return level += 3; }

APART int scale(int v) { return v * 5; }
APART int scale(double v) { return (int)v + 1; }
API int both_scales(int v, double w) { return scale(v) + scale(w); }
API int int_scale(int v) { return scale(v) + 1; }

// Names that end in a number, each of one thing.
API int step_2(int v) { return v * 7; }
APART int inner_2(int v) { return v * 11; }
API int calls_step(int v) { return step_2(v) + inner_2(v) + 1; }
API int rec_3(int v) { return v < 2 ? 1 : rec_3(v - 1) * v + rec_3(v - 2); }
typedef int (*OfInt)(int);
API OfInt pick_step(int which) { return which ? step_2 : inner_2; }
#ifdef _MSC_VER
extern "C" __declspec(dllexport) int mark_2 = 5;
#else
extern "C" __attribute__((visibility("default"))) int mark_2 = 5;
#endif
static int seen_2 = 4;
API int marks(int v) { seen_2 += v; return mark_2++ * seen_2; }
API int own_mark(void) { static int kept_2 = 5; return kept_2 += 2; }
// `turn_2` is not in the function, and no name for its parameter.
int turn_2 = 6;
API int next_turn(void) { return turn_2 += 9; }
API int turns(int turn) {
    int sum = turn * 3;
    { static int turn = 8; sum += turn += 3; }
    return sum + turn;
}

#ifdef _MSC_VER
extern "C" int _fltused = 0;
extern "C" int entry(void *, unsigned, void *) { return 1; }
#endif
