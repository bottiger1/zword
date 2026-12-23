// A library in two releases, for tables whose rows changed. LEVEL 2 adds a
// row to some.
struct Field {
    const char *name;
    int kind;
    int offset;
    long flags;
    const char *shown;
};
// Longer than a Field by one number, and twice as long.
struct Odd {
    const char *name;
    long values[4];
};
struct Wide {
    const char *name;
    long values[7];
};
struct Map {
    void *fields;
    int count;
    const char *owner;
    Map *base;
};

struct Lamp {
    static const char *owner() { return LEVEL == 1 ? "lamp" : "a lamp"; }
};
struct Door {};
struct Wall {};
struct Tree {};
struct Bird {};
struct Fish {};
struct Frog {};

template <class T> Map *list(T *);

#define COUNT(a) int(sizeof(a) / sizeof(*(a)))
#define LIST(type, name, link, ...) ROWS(Field, type, name, link, __VA_ARGS__)
#define ROWS(row, type, name, link, ...)                                       \
    template <> Map *list<type>(type *) {                                      \
        static Map map;                                                        \
        static row fields[] = {__VA_ARGS__};                                   \
        map.fields = fields;                                                   \
        map.count = COUNT(fields);                                             \
        map.owner = name;                                                      \
        map.base = link;                                                       \
        return &map;                                                           \
    }

extern Map no_map;
#if LEVEL == 1
#define MORE
#define LINK 0
#else
#define MORE , {"added", 4, 48, 2, 0}
#define LINK &no_map
#endif

// The table is the same; the function is not.
LIST(Lamp, Lamp::owner(), LINK, {"width", 1, 8, 2, 0}, {"height", 1, 12, 2, "h"},
     {"color", 3, 16, 6, 0}, {"power", 1, 20, 2, "p"})
// A row more.
LIST(Door, "door", 0, {"open", 5, 8, 2, 0}, {"angle", 1, 12, 2, "a"},
     {"speed", 1, 16, 6, 0} MORE)
LIST(Wall, "wall", 0, {"long", 1, 8, 2, 0}, {"high", 1, 12, 2, "g"},
     {"thick", 1, 16, 6, 0}, {"hard", 1, 24, 2, "d"} MORE)
LIST(Tree, "tree", 0, {"age", 1, 8, 2, 0}, {"rings", 2, 12, 2, "r"},
     {"kind", 3, 16, 6, 0}, {"leaves", 1, 24, 2, "l"}, {"roots", 1, 28, 2, "t"})
// One row, which alone does not say how long a row is.
LIST(Bird, "bird", LINK, {"wings", LEVEL, 8, 2, 0})
// One row of another type: that of the others does not fit it.
ROWS(Odd, Fish, "fish", LINK, {"scales", {LEVEL, 5, 6, 7}})
ROWS(Wide, Frog, "frog", LINK, {"legs", {LEVEL, 5, 6, 7, 8, 9, 10}})
