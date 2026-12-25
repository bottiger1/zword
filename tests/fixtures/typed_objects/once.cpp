// Values a statement reads once, right after they were made: written in it
// where C computes the same there, and left where it may not.
// Built like mirrors.cpp (build.sh).
#ifdef _MSC_VER
#define ALONE __declspec(noinline)
#define API extern "C" __declspec(dllexport)
typedef unsigned long long size;
extern "C" int _fltused = 1;
#else
#define ALONE __attribute__((noipa))
#define API extern "C" __attribute__((visibility("default")))
typedef unsigned long size;
#endif

struct Entry { int key; int count; short part; Entry *next; };
struct Table {
    Entry *first;
    unsigned resets;
    int size;
    ALONE Entry *find(const char *name);
};
struct Slot { const char *name; Entry *entry; unsigned resets; long long wide; };

Slot slots[3];
int total;
static Table the_table;
volatile int spins;

ALONE Table &table() { spins = spins + 1; return the_table; }
ALONE Entry *Table::find(const char *name) {
    spins = spins + 2;
    return name[0] == 'a' ? first : first->next;
}
ALONE int compare(const char *one, const char *two) {
    spins = spins + 3;
    total = total + one[0];
    return one[0] - two[0];
}
ALONE void put(int one, int two) { spins = spins + one * two; }

// Written in the statement that reads it.
API void fill(Slot *slot) {
    slot->name = "one";
    slot->entry = table().find("one");
    slot->resets = table().resets;
    slot->name = "another";
    slot->entry = table().find("another");
}
API void greater(const char *one, const char *two, Table *of) {
    if (compare(one, two) > 0) {
        put(1, 2);
        of->size = 7;
    }
}
API int behind(Table *of) { return of->first->next->count; }

// The call changes what the statement reads beside it.
API void beside_memory(const char *one, const char *two) {
    int found = compare(one, two);
    if (found > total) put(1, 2);
}
// Another call stands beside it.
API void beside_call(Slot *slot, const char *one) {
    Entry *found = table().first;
    slot->wide = compare(one, one) + found->count;
}
// The place of the store is read after the call.
API void into_read(Table *of, const char *one) {
    int found = compare(one, one);
    of->first->count = found;
}
// Only one way of the condition reads it.
API int one_way(const char *one, const char *two, int way) {
    int found = compare(one, two);
    if (way != 0 && found > 2) return total;
    return way;
}
// Without optimisation `key` and `found` are the values their slots hold: the
// text calls them so, wherever they are written.
API void named(const char *one, const char *two, int at) {
    int key = at * 3 + 1;
    if (compare(one + key, two) > 0) put(key, 2);
    int found = compare(two, one + key);
    if (found > 5) put(1, 2);
}

class type_info {
public:
    virtual ~type_info();
};
type_info::~type_info() {}
ALONE void operator delete(void *, size bytes) { total = (int)bytes; }
ALONE void operator delete(void *) { total = 1; }
struct Level {
    int height;
    Level(int of) : height(of) {}
    virtual int rise(int by);
    virtual void climb();
};
struct Stair : Level {
    Stair(int of) : Level(of) {}
    int rise(int by);
};
ALONE int Level::rise(int by) { return spins + by; }
ALONE int Stair::rise(int by) { return spins * by; }
Level *levels[2];
ALONE void *operator new(size bytes) { return (char *)slots + bytes; }
API void build() {
    levels[0] = new Level(1);
    levels[1] = new Stair(2);
}
ALONE int doubled(int of) {
    spins = spins + of;
    return of * 2 + total;
}
// The note on the virtual call stands where the call does.
void Level::climb() {
    if (doubled(rise(3)) <= 4) return;
    height = 5;
}
ALONE void keep(Entry *what, int most) { spins = what->count + most; }
// The counter has its name in every line.
API void counted(int count) {
    for (int at = 1; at < count; at++) {
        keep(the_table.find(slots[at].name), count);
        total = total + at;
    }
}
// The condition is evaluated after the call, and the argument behind it in any
// order: `total` is read once `compare` has changed it.
API void chosen_first(const char *one, const char *two) {
    int found = compare(one, two);
    put(found > 3 ? 100 : 7, total);
    spins = 1;
}
// Nothing but the condition reads anything.
API void chosen_alone(const char *one, const char *two, int way) {
    int found = compare(one, two);
    put(found > 3 ? way : 7, 5);
    spins = 1;
}
API double weight(int of) { return of * 0.5 + spins; }
// The register `weight` returns in is in its prototype.
API long long weighed(int of) {
    double all = weight(of);
    return (long long)all;
}
