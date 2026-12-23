// Tables and start-up code no search of the image's own references finds.
// Built by build.sh: hidden_0.so and hidden_1.so store different numbers at
// start-up and hold the same rows; hidden_resolver.so has a function that
// runs before the loader makes the constant data read-only, and so has
// hidden_exported.so, by the symbol of a function it exports.
#define API extern "C" __attribute__((visibility("default"), noinline))
struct Row {
    const char *name;
    int limit;
    int kind;
};
__attribute__((noinline)) static int walk(const Row *rows, int count, int start) {
    for (int at = 0; at < count; at++)
        start = start * 3 + rows[at].limit + rows[at].name[0];
    return start;
}

static Row hidden[] = {{"hide one", 1, 1}, {"hide two", 2, 1}, {"hide three", 3, 1}, {"hide four", 4, 1}, {"hide five", 5, 1}};
thread_local Row *current = hidden;
struct Stores {
    Stores() { current[2].limit = 99 - 22 * EDIT; }
};
static Stores stores;
API int use_hidden(int start) { return walk(hidden, 5, start) + 1; }

static const Row fixed[] = {{"fix one", 1, 1}, {"fix two", 2, 1}, {"fix three", 3, 1}, {"fix four", 4, 1}, {"fix five", 5, 1}};
API int use_fixed(int start) { return walk(fixed, 5, start) + 2; }

// Nothing counts these rows: eight of them, or four of twice the size.
static const Row grouped[] = {{"group a", 1, 1}, {"group b", 2, 1}, {"group c", 3, 1}, {"group d", 4, 1},
                              {"group e", 5, 1}, {"group f", 6, 1}, {"group g", 7, 1}, {"group h", 8, 1}};
API int use_grouped(int at) { return grouped[at].limit; }

#ifdef RESOLVER
extern "C" {
static int plain() { return 1; }
static int (*choose())() { return plain; }
#ifdef EXPORTED
int chosen() __attribute__((ifunc("choose"), visibility("default")));
#else
int chosen() __attribute__((ifunc("choose"), visibility("hidden")));
#endif
}
API int use_chosen() { return chosen(); }
#endif
