// Pointers the code converts to one class, and to two.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif

struct Item { int kind; int hits; int score; int rank; };
struct Crate : Item { char label[0x40]; int extra; int weight; };
struct Lamp { int power; int color; int angle; int range; };
struct Slot { long long tag; unsigned long long word; };
volatile int g_calls;
Crate g_crates[4];

NI Item *find(int index) { g_calls = g_calls + 1; return index < 4 ? &g_crates[index] : 0; }
NI void open_crate(Crate *crate) { g_calls = g_calls + crate->extra; }
NI void note(Item *item) { g_calls = g_calls + item->kind; }
NI void light(Lamp *lamp) { g_calls = g_calls + lamp->power; }

// `find` gives an Item, which the source converts to the class that `extra` is of.
EX void fill(int index) {
    Crate *crate = (Crate *)find(index);
    if (!crate) return;
    crate->kind = 1; crate->hits += 2; crate->score = 3;
    if (crate->extra) open_crate(crate);
    crate->rank = 4;
}
// Two members are read through it.
EX void twice(int index) {
    Crate *crate = (Crate *)find(index);
    if (!crate) return;
    crate->kind = 1; crate->hits = 2;
    if (crate->extra) open_crate(crate);
}
// One value is an Item on one way and a Lamp on the other.
EX void either(Slot *slot) {
    unsigned long long word = slot->word;
    if (slot->tag) {
        Item *item = (Item *)word;
        note(item);
        item->kind = 1; item->hits += 2; item->score = 3; item->rank = 4;
    } else {
        Lamp *lamp = (Lamp *)word;
        light(lamp);
        lamp->power = 5; lamp->color += 6; lamp->angle = 7; lamp->range = 8;
    }
}
