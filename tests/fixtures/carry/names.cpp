// Names both releases show, on functions that are not the same. Six files in
// one, chosen by PART; the last three are linked in another order in the next
// release and optimized at link time by GCC, which numbers their resets.
#include <string.h>

#ifdef _MSC_VER
#define API __declspec(dllexport)
#define APART __declspec(noinline)
#else
#include <functional>
#include <new>
#define API
#define APART __attribute__((noinline))
#endif

struct Item {
    int kind, width, height, weight;
};
typedef int (*Compare)(const Item *, const Item *);
API void sort_items(Item *items, int count, Compare compare);

struct Settings {
    int id;
#ifdef NEXT
    int brightness;
#endif
    int volume, speed, depth;
};
typedef void (*Setter)(Settings &, int);
API void add_option(const char *name, Setter set);
#ifndef _MSC_VER
typedef std::function<void(Settings &, int)> Hook;
void add_hook(const char *name, Hook set);
#endif
API void keep(void (*reset)());

#if PART == 1
// The comparison of this file goes, and the next one gets its own.
#ifndef NEXT
static int compare(const Item *a, const Item *b) {
    return a->width * 3 - b->width * 3 + a->height;
}
API void sort_stock(Item *items, int count) { sort_items(items, count, compare); }
#else
API void sort_stock(Item *items, int count) {
    if (count > 1) items[0] = items[count - 1];
}
#endif
#elif PART == 2
#ifdef NEXT
static int compare(const Item *a, const Item *b) {
    return a->width * 3 - b->width * 3 + a->height;
}
API void sort_menu(Item *items, int count) { sort_items(items, count, compare); }
#else
API void sort_menu(Item *items, int count) {
    for (int i = 0; i < count; i++) items[i].kind ^= 5;
}
#endif
#elif PART == 3
// Functions of a template by an enumerator, whose number is in their names.
enum class Field {
    id,
#ifdef NEXT
    brightness,
#endif
    volume,
    speed
};
struct Values {
    int fields[8];
    int changed;
};
template <Field F> API void set_field(Values &values, int value) {
    values.fields[(int)F] = value * 7 + 3;
    values.changed = 1;
}
#ifdef NEXT
template API void set_field<Field::brightness>(Values &, int);
#endif
template API void set_field<Field::volume>(Values &, int);
template API void set_field<Field::speed>(Values &, int);

// Functions that only the length of an array in their names tells apart.
#ifdef NEXT
enum { WEAPONS = 5, AMMO = 6 };
#else
enum { WEAPONS = 4, AMMO = 5 };
#endif
API void clear(int (&weapons)[WEAPONS]) {
    for (int i = 0; i < WEAPONS; i++) weapons[i] = (weapons[i] ^ 77) * 3;
}
API void clear(int (&ammo)[AMMO]) {
    for (int i = 0; i < AMMO; i++) ammo[i] = (ammo[i] ^ 77) * 3;
}

#if __cplusplus >= 202002L
// By a value of class type, whose zeroes the name leaves out.
struct Key {
    int id;
};
template <Key K> API void set_key(Values &values, int value) {
    values.fields[K.id] = value * 5 + 1;
    values.changed = 2;
}
#ifdef NEXT
template API void set_key<Key{(int)Field::brightness - 1}>(Values &, int);
#endif
template API void set_key<Key{(int)Field::volume - 1}>(Values &, int);
template API void set_key<Key{(int)Field::speed - 1}>(Values &, int);
#endif

// Functions without a name, which the compiler numbers as they come.
static int clamp(int value) { return value < 0 ? 0 : value > 100 ? 100 : value; }

API void register_options() {
#ifdef NEXT
    add_option("brightness", [](Settings &s, int value) { s.brightness = clamp(value); });
#endif
    add_option("volume", [](Settings &s, int value) { s.volume = clamp(value); });
    add_option("speed", [](Settings &s, int value) { s.speed = clamp(value); });
}

#ifndef _MSC_VER
// In a member function that is defined in its class they are weak symbols.
struct Hooks {
    void install() {
#ifdef NEXT
        add_hook("brightness", [](Settings &s, int value) { s.brightness = clamp(value) * 3; });
#endif
        add_hook("volume", [](Settings &s, int value) { s.volume = clamp(value) * 3; });
        add_hook("speed", [](Settings &s, int value) { s.speed = clamp(value) * 3; });
    }
};
void install_hooks() { Hooks().install(); }

alignas(Hook) static char hooks[32][sizeof(Hook)];
static int hooked;
void add_hook(const char *, Hook set) { new (hooks[hooked++]) Hook(std::move(set)); }
#endif

struct Row {
    const char *name;
    Setter set;
};
static Row rows[32];
static int used;
API void add_option(const char *name, Setter set) {
    rows[used].name = name;
    rows[used++].set = set;
}

API void sort_items(Item *items, int count, Compare compare) {
    for (int i = 1; i < count; i++) {
        if (compare(items + i - 1, items + i) > 0) {
            Item item = items[i];
            items[i] = items[i - 1];
            items[i - 1] = item;
        }
    }
}
API int area(const Item *item) { return item->width * item->height + 77; }

static void (*kept[8])();
static int count_kept;
API void keep(void (*reset)()) { kept[count_kept++ & 7] = reset; }
API void run_kept() {
    while (count_kept) kept[--count_kept & 7]();
}
#else
struct State {
    int count;
    char buffer[128];
};
static State state;
static APART void reset() {
    state.count = 0;
    memset(state.buffer, 0, sizeof state.buffer);
}
#define JOIN2(name, part) name##part
#define JOIN(name, part) JOIN2(name, part)
API void JOIN(start_, PART)() {
    keep(reset);
    reset();
}
API int JOIN(get_, PART)(int at) { return state.buffer[at & 127] * PART + state.count; }
#endif
