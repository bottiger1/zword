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

__declspec(noinline) __declspec(dllexport) int wide_length(const wchar_t *text) {
    int length = 0;
    while (text[length])
        ++length;
    g_sink = length;
    return length;
}

__declspec(noinline) __declspec(dllexport) int report(const char *format, ...) {
    return g_sink = format[0];
}

__declspec(noinline) __declspec(dllexport) int hash_of(const char *bytes, int size) {
    int hash = 7;
    for (int i = 0; i < size; ++i)
        hash = hash * 31 + bytes[i];
    return g_sink = hash;
}

// Characters of two bytes: `A\0` alone looks like "A".
__declspec(dllexport) int wide_strings(const wchar_t *text) {
    return wide_length(text ? text : L"A") + report("%d %ls", 1, L"B");
}

__declspec(dllexport) const wchar_t *wide_result(const wchar_t *text) {
    return text ? text : L"C";
}

__declspec(dllexport) int formats(const Item *item) {
    return report("%5.*d%% %s", 3, item->id, "D") + report("%c%p", 'x', "E");
}

// The address of an array is compared, and its characters.
extern const char none[] = "none";

__declspec(dllexport) int is_none(const char *text) {
    return text == none || hash_of(none, 4) == hash_of(text, 4) || report("none") == 0;
}

// Constants that go on behind a NUL.
__declspec(dllexport) int counted(const char *text) {
    int sum = hash_of("a\0\0b", 4) + hash_of("\0\0\0", 3) + hash_of("ab\0cd", 5);
    sum += hash_of("abc\0def", 8) + hash_of(text ? text : "K\0\0L", 4);
    return sum + hash_of("size", 5) + hash_of("F", 2);
}

__declspec(noinline) __declspec(dllexport) int between(const char *at, const char *end) {
    int sum = 0;
    for (; at != end; ++at)
        sum += *at;
    return g_sink = sum;
}

__declspec(noinline) __declspec(dllexport) int listed(const char *names) {
    int count = 0;
    for (; *names; ++names, ++count)
        while (*names)
            ++names;
    return g_sink = count;
}

// Its last byte, and what is behind an array, start no string.
static const char digits[4] = {'0', '1', '2', '3'};
__declspec(dllexport) int ends(void) {
    const char *text = "hello";
    return between(text, text + 5) + between(digits, digits + 4) + between(text + 3, text + 5);
}

// Constants that go on behind a NUL, where no number says so.
__declspec(dllexport) int uncounted(const Item *item) {
    int sum = hash_of("a\0b", item->id) + hash_of("\0xyz", item->id ? 3 : 1);
    return sum + listed("a\0b\0") + hash_of("G", item->id);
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
    put("", 1);
    put("%d", 3);
    item->print("1", 2);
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
