// Writable tables whose address a function takes, and what it does with it.
// Built by build.sh.
#define API extern "C" __attribute__((visibility("default"), noinline))
#define NOINLINE __attribute__((noinline))

struct Row {
    const char *name;
    long limit;
};
struct Item {
    int kind, level;
};

NOINLINE static int find(const char *key, const Row *rows, int count) {
    for (int at = 0; at < count; at++)
        if (rows[at].name[0] == key[0]) return at;
    return -1;
}
API void lookup(const int *kind, Item **item);

// Only given to `find`, which reads it. What it stores in is the item.
Row given[] = {{"given one", 11}, {"given two", 12}, {"given three", 13}};
API int use_given(const char *key) {
    int kind = find(key, given, 3);
    Item *item;
    lookup(&kind, &item);
    item->kind = kind;
    item->level = 7;
    return kind + 1;
}

// Steps along it and stores in each row.
Row stepped[] = {{"step one", 21}, {"step two", 22}, {"step three", 23}};
API int use_stepped(const char *key, long by) {
    for (Row &row : stepped) row.limit = row.limit * by + key[0];
    return find(key, stepped, 3) + 1;
}

// Given to a function that stores in it.
Row filled[] = {{"fill one", 31}, {"fill two", 32}, {"fill three", 33}};
NOINLINE static void fill(Row *rows, long by) {
    for (int at = 0; at < 3; at++) rows[at].limit = by * at + rows[at].limit;
}
API int use_filled(const char *key, long by) {
    fill(filled, by);
    return find(key, filled, 3) + 1;
}
