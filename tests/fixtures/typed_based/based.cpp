// Memory a call returns, kept in a member of a class with an empty base, or
// of a class whose name has a function's type in it. See README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
#else
#define API extern "C" __attribute__((noipa))
#endif
typedef unsigned long long Size;

struct Empty {};
struct Tag { char tag; };
template <class T> struct Memory { T *items; int count, step; };
template <class T> struct List : Empty { Memory<T> memory; int size; T *view; };
template <class T, class Less> struct Pair { T first; int second; };
struct Item { int id, size; };
typedef Pair<int, bool (*)(int, int)> Entry;
struct Tree { Entry *entries; int count; };
union Both { int *numbers; float *reals; };
struct Either : Empty { Both both; int size; };
struct Any : Empty { void *any; int size; };
struct Tagged : Tag { int *items; int size; };
struct Apart : Empty { int *items; float *reals; int size; };

API void *take(Size bytes) { static char room[4096]; return room + bytes % 64; }
API void *grow(void *old, Size bytes) { return (char *)old + bytes % 64; }

// Two calls, one value: what the member is of.
API void grow_bools(List<bool> *l, unsigned n) {
    bool *old = l->memory.items;
    l->memory.count = n;
    l->memory.items = (bool *)(old ? grow(old, n) : take(n));
    l->view = l->memory.items;
    l->size++;
}
API void grow_ints(List<int> *l, unsigned n) {
    int *old = l->memory.items;
    l->memory.count = n;
    l->memory.items = (int *)(old ? grow(old, n * 4ull) : take(n * 4ull));
    l->view = l->memory.items;
    l->size++;
}
API void grow_items(List<Item *> *l, unsigned n) {
    Item **old = l->memory.items;
    l->memory.count = n;
    l->memory.items = (Item **)(old ? grow(old, n * 8ull) : take(n * 8ull));
    l->view = l->memory.items;
    l->size++;
}
API void fill_ints(List<int> *l, int n) {
    int *items = (int *)(l->memory.items ? grow(l->memory.items, n * 4ull) : take(n * 4ull));
    l->memory.items = items;
    for (int i = l->size; i < n; i++) items[i] = i * 3;
    l->size = n;
}
API void grow_tagged(Tagged *l, unsigned n) {
    l->items = (int *)(l->items ? grow(l->items, n * 4ull) : take(n * 4ull));
    l->size = n;
}
// The class's name has the type of a function in it.
API void grow_entries(Tree *t, int n) {
    t->entries = (Entry *)(t->entries ? grow(t->entries, n * 8ull) : take(n * 8ull));
    t->count = n;
}
API void fill_entries(Tree *t, int n) {
    Entry *entries = (Entry *)take(n * 8ull);
    t->entries = entries;
    for (int i = t->count; i < n; i++) entries[i].second = i;
    t->count = n;
}
// None of these says what the memory is.
API void grow_both(Either *e, unsigned n) {
    e->both.numbers = (int *)(e->both.numbers ? grow(e->both.numbers, n * 4ull) : take(n * 4ull));
    e->size = n;
}
API void grow_any(Any *a, unsigned n) {
    a->any = a->any ? grow(a->any, n * 4ull) : take(n * 4ull);
    a->size = n;
}
API void keep_apart(Apart *a, int n) {
    void *kept = n > 4 ? take(n) : grow(a->items, n);
    a->items = (int *)kept;
    a->reals = (float *)kept;
}
API void *keep_some(List<int> *l, unsigned n) {
    void *kept = n > 4 ? take(n) : grow(l->view, n);
    if (n & 1) l->memory.items = (int *)kept;
    return kept;
}
// The memory holds what the member does not say.
API void keep_shorts(List<int> *l, int n) {
    short *shorts = (short *)(n > 4 ? take(n * 4ull) : grow(l->view, n * 4ull));
    l->memory.items = (int *)shorts;
    shorts[1] = 7;
    shorts[n] = 9;
}
