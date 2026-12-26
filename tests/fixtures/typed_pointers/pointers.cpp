// Calls through pointers to functions with a declared type: a parameter, a
// global, a member of a table and a local copy, and what is none.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif

struct Item {
    int id;
    float low, high;
    int count;
};
struct Wide {
    long long part[4];
};

typedef int (*Find)(Item *item, int key);
typedef void (*Hook)(Item *item, int event);
typedef float (*Scale)(int steps, float by);
typedef double (*Curve)(double at);
typedef int (*Print)(const char *format, ...);
typedef Wide (*Make)(Item *item, int key);

struct Table {
    Find find;
    Hook hook;
    Scale scale;
};
union Either {
    Find find;
    Scale scale;
};

extern Table *g_table;
Table *g_table;
extern Hook g_hook;
Hook g_hook;

EXPORT int by_parameter(Item *item, Find search) {
    return search(item, item->count) + 1;
}

EXPORT void by_global(Item *item) {
    if (g_hook)
        g_hook(item, 7);
    item->count = 0;
}

EXPORT int by_table(Item *item) {
    return g_table->find(item, 3) + item->id;
}

EXPORT int by_local(Item *item, int key) {
    Find search = g_table->find;
    int first = search(item, key);
    item->count = first;
    return first + search(item, key + 1);
}

// The number is received where the callee takes it: a text may have to add it.
EXPORT float handed_number(Item *item, Scale scale, float by) {
    return scale(14, by) + 1.0f;
}

// A number alone, with integers of the caller still in their registers.
EXPORT double number_alone(Item *item, Curve curve) {
    return curve(item->low) + 1.0;
}

EXPORT int any_number(Item *item, Print print) {
    return print("%d %d", item->id, item->count) + 1;
}

EXPORT long long large_result(Item *item, Make make) {
    return make(item, 5).part[2];
}

// Which of the two it calls, the type does not say.
EXPORT int either(Item *item, Either *one) {
    return one->find(item, 9) + 1;
}

EXPORT int no_pointer(Item *item, long long address) {
    return ((Find)address)(item, 4) + 1;
}

// The product wraps, and that of two `int`s does not.
EXPORT int wrapped(Item *item, Find search, int key) {
    return search(item, key) * 3 + (g_table->find(item, 1) - key);
}

// A `bool` and a byte before the number: each argument keeps its conversion.
typedef float (*Blend)(bool on, float by, unsigned char part);
EXPORT float converted(Blend blend, int part, float by) {
    return blend(part, by, part) + 1.0f;
}

// `search` returns a number that this caller does not read.
EXPORT void ignored(Item *item, Find search) {
    search(item, 1);
    item->count = 0;
}

EXPORT int forwarded(Item *item, Find search) {
    return search(item, 2);
}

// A copy of a member of a union: which of them it is, its place does not say,
// unless they are all of one type.
EXPORT int either_copied(Item *item, Either *one, float by) {
    Scale scale = one->scale;
    if (!scale)
        return 0;
    return scale(item->id, by * 2) > 1.0f;
}

union Same {
    Find first, second;
};
EXPORT int same_copied(Item *item, Same *one) {
    Find find = one->second;
    if (!find)
        return 0;
    return find(item, 6) + 1;
}

// System V passes the last two integers on the stack, and the number first.
typedef int (*Many)(float by, int, int, int, int, int, int, int);
EXPORT int many_arguments(Many many, float by, int key) {
    return many(by * 2, 1, 2, 3, 4, 5, key, 7) + 1;
}

typedef int (*Take)(int key, Wide wide, float by);
EXPORT int by_value(Take take, Wide *wide, float by) {
    return take(3, *wide, by * 2) + 1;
}

// Microsoft x64 passes the last two on the stack.
typedef int (*Late)(int, int, int, int, float, double);
EXPORT int late_numbers(Late late, int key) {
    return late(key, 1, 2, 3, 2.5f, 1.5) + 1;
}

// Called as another type than the declared one.
typedef long long (*Any)();
EXPORT int other_type(Any any, int key, float by) {
    return ((int (*)(int, float))any)(key + 1, by * 2) + 1;
}

// System V passes `at` in XMM0 and `span` in two registers.
struct Point {
    float x, y;
};
struct Span {
    long long from, to;
};
struct Places {
    int count;
    int (*move)(Point at, int key);
    int (*cut)(Span span, float by);
    int (*fill)(int, int, int, int, int, Span span);
};
EXPORT int member_point(Places *places, float by, int key) {
    Point at = {by, by + 1};
    return places->move(at, key) + 1;
}
EXPORT int member_span(Places *places, float by, long long key) {
    Span span = {key, key + 1};
    return places->cut(span, by * 3) + 1;
}
// The span is on the stack, and a register holds the member before the call.
EXPORT int member_fill(Places *places, int key, long long from) {
    int (*fill)(int, int, int, int, int, Span) = places->fill;
    if (!fill) return 0;
    return fill(key, 2, 3, 4, 5, Span{from, 6}) + 1;
}
