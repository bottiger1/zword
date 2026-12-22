// Static tables of records behind small functions. Each EDIT_x changes one
// thing of one table; EDIT_SHIFT changes none and only moves everything.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#define NOINLINE __attribute__((noinline))
#endif

typedef void (*Handler)(int *);

struct Choice {
    const char *label;
    int value;
};

struct Field {
    const char *name;
    int type;
    int offset;
    unsigned short count;
    short flags;
    float scale;
    Handler handler;
    const Choice *choices;
};

struct Map {
    Field *rows;
    int count;
    const char *owner;
    Map *base;
};

#ifdef EDIT_SHIFT
API const char *shift_text(int at) {
    static const char *const texts[] = {"moved one", "moved two", "moved three", "moved four", "moved five"};
    return texts[at];
}
#endif

NOINLINE static void on_open(int *state) { state[0] = 1; }
NOINLINE static void on_close(int *state) { state[1] = 7; }

static const Choice speeds[] = {
    {"slow", 10},
    {"medium", 25},
#ifdef EDIT_NESTED
    {"fast", 75},
#else
    {"fast", 60},
#endif
};

struct Door {
    int health;
    int color;
    char label[16];
#ifdef EDIT_GROW
    char material[260];
#endif
    float speed;
    void *owner;
};

#define AT(m) (int)__builtin_offsetof(Door, m)
#ifdef _MSC_VER
#include <stddef.h>
#undef AT
#define AT(m) (int)offsetof(Door, m)
#endif

Map door_map;

#define ROW_HEALTH {"its_health", 5, AT(health), 1, 2, 0.5f, 0, 0},
#define ROW_COLOR {"its_color", 9, AT(color), 1, 6, 0.0f, 0, 0},

// The first row is empty, as some generators leave it; the map skips it.
API Map *door_describe() {
    static Field rows[] = {
        {0, 0, 0, 0, 0, 0.0f, 0, 0},
#ifdef EDIT_MOVE
        ROW_COLOR
        ROW_HEALTH
#else
        ROW_HEALTH
        ROW_COLOR
#endif
#ifdef EDIT_VALUE
        {"its_label", 8, AT(label), 260, 2, 0.0f, 0, 0},
#else
        {"its_label", 2, AT(label), 16, 2, 0.0f, 0, 0},
#endif
#ifdef EDIT_GROW
        {"its_material", 8, AT(material), 260, 2, 0.0f, 0, 0},
#endif
        {"its_speed", 1, AT(speed), 1, 6, 1.25f, 0, speeds},
        {"its_owner", 13, AT(owner), 1, 2, 0.0f, 0, 0},
#ifdef EDIT_HANDLER
        {"Open", 0, 0, 1, 8, 0.0f, on_close, 0},
#else
        {"Open", 0, 0, 1, 8, 0.0f, on_open, 0},
#endif
        {"Close", 0, 0, 1, 8, 0.0f, on_close, 0},
    };
    door_map.rows = &rows[1];
    door_map.count = (int)(sizeof(rows) / sizeof(rows[0])) - 1;
    door_map.owner = "door";
    return &door_map;
}

// A table handed on with its count.
API int sum_choices(const Choice *choices, int count, int start);
#ifdef EDIT_SUM
#define LAST 91
#else
#define LAST 90
#endif
static const Choice angles[] = {{"left", 270}, {"right", LAST}, {"back", 180}, {"front", 360}, {"up", 1}};
API int sum_choices(const Choice *choices, int count, int start) {
    for (int at = 0; at < count; at++)
        start += choices[at].value * (choices[at].label[0] & 3);
    return start;
}
API int sum_angles(int start) { return sum_choices(angles, 5, start) + 1; }

// The count says nothing of this buffer: it is no table of 4 records.
int plain[16] = {3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3};
API int take_ints(int *values, int count, int more) {
    int out = more;
    for (int at = 0; at < count; at++)
        out = out * 31 + values[at];
    return out;
}
API int first_ints(int more) { return take_ints(plain, 4, more) ^ 5; }

// Two readings: 4 records of two strings, or 8 strings of which 4 are used.
const char *pairs[] = {"a one", "a two", "b one", "b two", "c one", "c two", "d one", "d two"};
API int take_pairs(const char **values, int count, int more) {
    int out = more;
    for (int at = 0; at < count; at++)
        out = out * 31 + values[at][0];
    return out;
}
API int first_pairs(int more) { return take_pairs(pairs, 4, more) ^ 5; }

// A constructor the compiler may not run at build time: a static
// initialiser stores the rows.
struct Setting {
    const char *key;
    int kind;
    int limit;
    Handler apply;
    Setting(const char *k, int t, int l, Handler h) : key(k), kind(t), limit(l), apply(h) {}
};
#ifdef EDIT_RUNTIME
#define VOLUME_LIMIT 11
#else
#define VOLUME_LIMIT 10
#endif
static Setting settings[] = {
    Setting("volume", 1, VOLUME_LIMIT, on_open),
    Setting("bright", 1, 255, 0),
    Setting("title", 2, 64, on_close),
};
API int take_settings(Setting *rows, int count, int *state) {
    int out = 0;
    for (int at = 0; at < count; at++) {
        if (rows[at].apply)
            rows[at].apply(state);
        out += rows[at].limit * rows[at].kind + rows[at].key[0];
    }
    return out;
}
API int use_settings(int *state) { return take_settings(settings, 3, state) + 1; }

// One value of this table comes from another unit: it is not known.

#ifdef _MSC_VER
API int outside(int at) { static volatile int kept = 3; return kept + at; }
#else
extern "C" int outside(int at);
#endif
static Setting unknown[] = {
    Setting("first", 1, 21, 0),
    Setting("second", 1, outside(4), 0),
    Setting("third", 3, 23, 0),
};
API int use_unknown(int *state) { return take_settings(unknown, 3, state) + 2; }
