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
