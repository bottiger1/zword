// See README.md. Never run.
enum Kind {
    KIND_NONE = 0,
    KIND_FIRST = 12,
    KIND_SECOND,
    KIND_THIRD,
    KIND_FOURTH,
    KIND_FIFTH,
    KIND_LAST = 18
};

struct Item {
    int id;
    unsigned active : 1;
    unsigned visible : 1;
    unsigned level : 6;
    unsigned count : 12;
    unsigned locked : 1;
    int side : 3;
    unsigned char red : 1;
    unsigned char green : 1;
    unsigned char mode : 6;
    Kind kind;
    void (*print)(const char *text, int size);
};

extern "C" {

__declspec(dllexport) volatile int g_sink;

__declspec(noinline) __declspec(dllexport) void put(const char *text, int size) {
    g_sink = text[0] + size;
}
__declspec(noinline) __declspec(dllexport) void keep(const void *at, int size) {
    g_sink = *(const unsigned char *)at + size;
}
__declspec(noinline) __declspec(dllexport) Kind kind_of(const Item *item) {
    g_sink = 1;
    return item->kind;
}
__declspec(noinline) __declspec(dllexport) void work(int which) { g_sink = which * 3; }

// The table is entered with `kind - 12`; a kind below that is a `default`.
__declspec(dllexport) int by_kind(Kind kind) {
    switch (kind) {
    case KIND_FIRST: work(7); return 1;
    case KIND_SECOND: work(9); return 20;
    case KIND_THIRD: work(2); return 5;
    case KIND_FOURTH: work(8); return 77;
    case KIND_FIFTH: work(40); return 31;
    case KIND_LAST: work(6); return 2;
    default: return -1;
    }
}

__declspec(dllexport) int by_result(const Item *item) {
    switch (kind_of(item)) {
    case KIND_FIRST: work(17); return 1;
    case KIND_SECOND: work(19); return 20;
    case KIND_THIRD: work(12); return 5;
    case KIND_FOURTH: work(18); return 77;
    case KIND_LAST: work(16); return 2;
    default: work(1); return -1;
    }
}

__declspec(noinline) __declspec(dllexport) const char *name_of(const Item *item) {
    g_sink = 3;
    return item->id ? "item" : 0;
}

__declspec(dllexport) bool starts(Item *item, Item *other) {
    switch (kind_of(item)) {
    case KIND_FIRST:
        if (other) {
            other = (Item *)name_of(other);
            if (other)
                return false;
        }
        item->id = 0;
        return true;
    case KIND_SECOND:
    case KIND_FIFTH:
        return true;
    case KIND_THIRD:
        item->id = other->id;
        work(12);
        return true;
    case KIND_FOURTH:
        if (!name_of(item))
            return false;
        work(18);
        return true;
    case KIND_LAST:
        return false;
    }
    return false;
}

__declspec(dllexport) void default_string(const Item *item) {
    const char *name = name_of(item);
    put(name ? name : "", 1);
    const char *other = name_of(item + 1);
    keep(other ? other : "", 1);
}

__declspec(dllexport) int by_number(int number) {
    switch (number) {
    case 100: work(27); return 1;
    case 101: work(29); return 20;
    case 102: work(22); return 5;
    case 103: work(28); return 77;
    case 104: work(26); return 2;
    default: return 0;
    }
}

__declspec(dllexport) void short_strings(const Item *item) {
    put("0", 1);
    put("", 2);
    put("%d", 3);
    item->print("1", 4);
}

// No string: the bytes of a number that look like one.
static const unsigned number_table[4] = {0x31, 0x32, 0x33, 0x34};
__declspec(dllexport) void no_strings(void) {
    keep(&number_table[1], 4);
}

__declspec(dllexport) int tests(const Item *item) {
    if (item->active)
        work(1);
    if (!item->visible)
        work(2);
    if (item->level == 5)
        work(3);
    if (item->count > 100)
        work(4);
    if (item->active && item->locked)
        work(5);
    if (item->green)
        work(6);
    return item->mode;
}

__declspec(dllexport) int signed_field(const Item *item) { return item->side; }

__declspec(dllexport) void stores(Item *item, int level) {
    item->active = 1;
    work(1);
    item->visible = 0;
    work(2);
    item->level = level;
    work(3);
    item->count = 77;
    work(4);
    item->green = 1;
    work(5);
    item->mode = 3;
}

__declspec(dllexport) int early(const Item *item, int a) {
    int result = 0;
    if (item->id != 1) {
        work(1);
        if (a != 2) {
            work(2);
            if (a != 3) {
                work(3);
                if (item->kind != KIND_LAST) {
                    work(4);
                    return 5;
                }
                result = 9;
            } else {
                result = 8;
            }
        } else {
            result = 7;
        }
    }
    work(result);
    g_sink = a;
    return result;
}
}
