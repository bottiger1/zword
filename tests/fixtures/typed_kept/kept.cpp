// Memory a call returns, kept in a member that says what it is of. See
// README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
#else
#define API extern "C" __attribute__((noipa))
#endif

struct Item { int id, size; };
union Either { int *numbers; long long number; };
struct List {
    Item *items;
    int *marks;
    Item **sorted;
    void *any;
    long long handle;
    Either either;
    int count;
    const int *fixed;
    volatile int *ports;
    Item *first;
};
struct Named : Item { int name; };

API void *take(unsigned long long bytes) { static char room[4096]; return room + bytes % 64; }
API void *grow(void *old, unsigned long long bytes) { return (char *)old + bytes % 64; }
API long long number(int n) { return n * 3LL; }

// Two calls, one value: what the member is of.
API void grow_items(List *l, unsigned n) {
    l->items = (Item *)(l->items ? grow(l->items, n * 8ull) : take(n * 8ull));
    l->count = n;
}
API void grow_marks(List *l, unsigned n) {
    l->marks = (int *)(l->marks ? grow(l->marks, n * 4ull) : take(n * 4ull));
    l->count = n;
}
API void grow_sorted(List *l, unsigned n) {
    l->sorted = (Item **)(l->sorted ? grow(l->sorted, n * 8ull) : take(n * 8ull));
    l->count = n;
}
// The two values are one variable.
API void fill_items(List *l, int n) {
    Item *items = (Item *)(l->items ? grow(l->items, n * 8ull) : take(n * 8ull));
    l->items = items;
    for (int i = l->count; i < n; i++) items[i].size = i;
    l->count = n;
}
API void fill_marks(List *l, int n) {
    int *marks = (int *)(l->marks ? grow(l->marks, n * 4ull) : take(n * 4ull));
    l->marks = marks;
    for (int i = l->count; i < n; i++) marks[i] = i;
    l->count = n;
}
// Its elements are written before it is kept.
API int *new_marks(List *l, unsigned n) {
    int *marks = (int *)take(n * 4ull);
    marks[0] = 1;
    marks[n] = 2;
    l->marks = marks;
    return marks;
}
// None of these says what the memory is.
API void grow_any(List *l, unsigned n) {
    l->any = l->any ? grow(l->any, n * 8ull) : take(n * 8ull);
    l->count = n;
}
API void grow_either(List *l, unsigned n) {
    l->either.numbers = (int *)(l->either.numbers ? grow(l->either.numbers, n * 8ull) : take(n * 8ull));
    l->count = n;
}
API void keep_number(List *l, int n) {
    long long kept = n > 4 ? number(n) : number(n + 1);
    l->marks = (int *)kept;
    l->handle = kept;
}
API void *keep_some(List *l, unsigned n) {
    void *kept = n > 4 ? take(n) : grow(l->any, n);
    if (n & 1) l->marks = (int *)kept;
    return kept;
}
// What the class adds is written before it is kept as its base.
API void keep_named(List *l, int n) {
    Named *named = (Named *)take(sizeof(Named));
    named->id = n;
    named->name = 3;
    l->items = named;
}
// Written, then only read by who has the member.
API void keep_fixed(List *l, int n) {
    int *fixed = (int *)take(n * 4ull);
    fixed[0] = n;
    fixed[1] = 7;
    l->fixed = fixed;
}
API void keep_ports(List *l, int n) {
    int *ports = (int *)take(n * 4ull);
    ports[2] = n;
    l->ports = ports;
}
// The address is counted in bytes and tested as a number.
API int keep_checked(List *l, int n) {
    Item *items = (Item *)(l->items ? grow(l->items, n * 8ull) : take(n * 8ull));
    l->items = items;
    if ((unsigned long long)items & 7) return 1;
    *(int *)((char *)items + 4) = n;
    return items == l->first;
}
// Two members that say different things of it.
API void keep_twice(List *l, int n) {
    void *kept = n > 4 ? take(n) : grow(l->any, n);
    l->items = (Item *)kept;
    l->marks = (int *)kept;
}
// Returned as what the member is not.
API float *give_marks(List *l, int n) {
    int *marks = (int *)take(n * 4ull);
    l->marks = marks;
    return (float *)marks;
}
API void keep_rows(List *l, int n) {
    for (int i = 0; i < n; i++) {
        Item *items = (Item *)(i & 1 ? grow(l->items, i * 8ull) : take(i * 8ull));
        items->size = i;
        l->items = items;
    }
}

#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
