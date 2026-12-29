// Frame addresses kept from one routine of a function for another: its body and
// its handler run in one frame. See README.md.
typedef unsigned long long uint64;
#define EXPORT extern "C"
#define NOINLINE __attribute__((noipa))
#define FRAME ((void **)__builtin_frame_address(0))

volatile int g_sink;

NOINLINE int find(const int *key) { return key[0] + g_sink; }
NOINLINE int fail(const int *key) {
    if (key[0] != g_sink) throw 5;
    return key[1];
}

// No handler: the index comes from an array of the frame, the pointer from a
// parameter.
struct Item { int value, next[3]; };
struct Table { Item *items; int count; };
EXPORT int found(Table *table, int key) {
    int box[4] = {key, key + 1, key + 2, key + 3};
    unsigned short at = (unsigned short)find(box);
    table->items[at].value = key;
    return g_sink;
}

// The body keeps the address, the handler stores through it.
EXPORT int kept_for_handler(int key, void *value) {
    int box[4] = {key, 2, 3, 4};
    void **volatile to = FRAME;
    try {
        fail(box);
    } catch (int) {
        to[(unsigned short)find(box)] = value;
    }
    return g_sink;
}
// The same in halves.
EXPORT int halves_for_handler(int key, void *value) {
    int box[4] = {key, 2, 3, 4};
    volatile unsigned low = (unsigned)(uint64)FRAME;
    volatile unsigned high = (unsigned)((uint64)FRAME >> 32);
    try {
        fail(box);
    } catch (...) {
        void **to = (void **)((uint64)high << 32 | low);
        to[(unsigned short)find(box)] = value;
    }
    return g_sink;
}
// The handler keeps it, the body stores through it.
EXPORT int kept_by_handler(void **other, int key, void *value) {
    int box[4] = {key, 2, 3, 4};
    void **volatile to = other;
    try {
        fail(box);
    } catch (int) {
        to = FRAME;
    }
    to[(unsigned short)find(box)] = value;
    return g_sink;
}
