// Tables whose rows the file does or does not say. Each `use_` function
// names one table; what the comment above it says holds for the running
// program. Built by build.sh and build_msvc.sh.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)
#define SHARED __declspec(dllexport)
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#define NOINLINE __attribute__((noinline))
#define SHARED __attribute__((visibility("default")))
#endif
#include <stdlib.h>

struct Row {
    const char *name;
    int limit;
    int kind;
};
#ifndef EDIT
#define EDIT 0
#endif

NOINLINE static int walk(const Row *rows, int count, int start) {
    for (int at = 0; at < count; at++)
        start = start * 3 + rows[at].limit + rows[at].name[0];
    return start;
}

// An initialiser doubles every limit: 41 becomes 82.
static Row looped[] = {{"loop one", 41, 1}, {"loop two", 42, 2}, {"loop three", 43, 3}};
struct Doubled {
    Doubled() {
        for (Row &row : looped)
            row.limit *= 2;
    }
};
static Doubled doubled;
API int use_looped(int start) { return walk(looped, 3, start) + 1; }

// An initialiser writes through a pointer another object holds.
static Row held[] = {{"held one", 51, 1}, {"held two", 52, 2}, {"held three", 53, 3}};
struct Holder {
    int state;
    Row *rows;
};
extern SHARED Holder holder;
Holder holder = {1, held};
struct Through {
    Through() { holder.rows[1].limit = 99; }
};
static Through through;
API int use_held(int start) { return walk(held, 3, start) + 2; }

// An initialiser calls a function of this image that writes.
static Row called[] = {{"call one", 61, 1}, {"call two", 62, 2}, {"call three", 63, 3}};
API void raise_limit(Row *rows, int by) { rows[2].limit += by; }
struct Calls {
    Calls() { raise_limit(called, 7); }
};
static Calls calls;
API int use_called(int start) { return walk(called, 3, start) + 3; }

// The C library sorts it as the program starts.
static Row sorted[] = {{"sort one", 73, 1}, {"sort two", 72, 2}, {"sort three", 71, 3}};
static int by_limit(const void *a, const void *b) { return ((const Row *)a)->limit - ((const Row *)b)->limit; }
struct Sorts {
    Sorts() { qsort(sorted, 3, sizeof(Row), by_limit); }
};
static Sorts sorts;
API int use_sorted(int start) { return walk(sorted, 3, start) + 4; }

// An initialiser reads it and no code writes it: the file says its rows.
static Row counted[] = {{"count one", 81 + EDIT, 1}, {"count two", 82, 2}, {"count three", 83, 3}};
static int total = walk(counted, 3, 1);
API int use_counted(int start) { return walk(counted, 3, start) + total; }

// The program may write it later: the file says what it starts with.
static Row later[] = {{"late one", 91, 1}, {"late two", 92, 2}, {"late three", 93, 3}};
API void set_later(int at, int limit) { later[at].limit = limit; }
API int use_later(int start) { return walk(later, 3, start) + 5; }

// Twelve rows of 16 bytes. The 6 is an identifier, not a count.
static const Row levels[] = {{"level a", 1, 1}, {"level b", 2, 1}, {"level c", 3, 1}, {"level d", 4, 1},
                             {"level e", 5, 1}, {"level f", 6, 1}, {"level g", 7, 1}, {"level h", 8, 1},
                             {"level i", 9, 1}, {"level j", 10, 1}, {"level k", 11, 1}, {"level l", 12, 1}};
API int note(const Row *rows, int id) { return rows[id & 1].limit * id; }
API int use_levels(int start) { return note(levels, 6) + start; }

// Six rows of 32 bytes that read as twelve of 16: the search says the size.
struct Alias {
    const char *from;
    long long first;
    const char *to;
    long long second;
};
static const Alias aliases[] = {{"alias a", 1, "to a", 2}, {"alias b", 3, "to b", 4}, {"alias c", 5, "to c", 6},
                                {"alias d", 7, "to d", 8}, {"alias e", 9, "to e", 10}, {"alias f", 11, "to f", 12}};
static int by_name(const void *a, const void *b) { return ((const Alias *)a)->from[6] - ((const Alias *)b)->from[6]; }
API const void *use_aliases(const Alias *key) { return bsearch(key, aliases, 6, sizeof(Alias), by_name); }

// Rows that hold a place inside an object of another image.
#ifndef _MSC_VER
extern "C" char far_away[];
struct Place {
    const char *name;
    const char *at;
    int size;
};
extern const Place places[];
const Place places[] = {{"place a", far_away + 5 + EDIT, 1}, {"place b", far_away, 2}, {"place c", far_away + 9, 3}};
API int walk_places(const Place *rows, int count, int start) {
    for (int at = 0; at < count; at++)
        start = start * 3 + rows[at].size + rows[at].at[0];
    return start;
}
API int use_places(int start) { return walk_places(places, 3, start) + 1; }
#endif
