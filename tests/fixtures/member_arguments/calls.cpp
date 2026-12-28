// Addresses of members that start where another does, given to calls. See README.md.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT extern "C"
#define NOINLINE __attribute__((noinline))
#endif

volatile int g_sink;
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
volatile float g_scale;

struct Memory { int *data; int room; };
struct List {
    Memory memory;
    int count;
    NOINLINE void clear() { g_sink = count; count = 0; }
};
struct Rules { List list; };
struct Owned : List { int owner; };
struct Shop {
    int open;
    List items;
    Rules rules;
    Memory spare;
};
struct Stall { int open; Owned owned; };
struct Pair { long long first, second; };

NOINLINE void moved(int how, Memory *from, List *to) {
    g_sink = how + from->room + to->count;
    from->room = 1;
    to->count = 2;
}
NOINLINE void scaled(float by, Memory *from, List *to) {
    g_scale = by;
    g_sink = from->room + to->count;
    from->room = 1;
    to->count = 2;
}
NOINLINE void paired(Pair by, Memory *from, List *to, Memory *rest) {
    g_sink = (int)(by.first + by.second) + from->room + to->count + rest->room;
    from->room = 1;
    to->count = 2;
    rest->room = 3;
}

NOINLINE void grown(Memory *memory) { g_sink = memory->room; memory->room = 4; }

EXPORT void clear_items(Shop *shop) { shop->items.clear(); shop->open = 1; }
EXPORT void clear_rules(Shop *shop) { shop->rules.list.clear(); shop->open = 2; }
EXPORT void move_items(Shop *shop) { moved(5, &shop->items.memory, &shop->rules.list); shop->open = 3; }
EXPORT void scale_items(Shop *shop) { scaled(1.5f, &shop->spare, &shop->items); shop->open = 4; }
EXPORT void pair_items(Shop *shop) {
    Pair by = {1, 2};
    paired(by, &shop->spare, &shop->items, &shop->rules.list.memory);
    shop->open = 5;
}
EXPORT void grow_owned(Stall *stall) { grown(&stall->owned.memory); stall->open = 6; }
