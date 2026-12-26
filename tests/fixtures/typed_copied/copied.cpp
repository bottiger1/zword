// Addresses of elements given to the functions that copy memory. See
// README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
#else
#define API extern "C" __attribute__((noipa))
#endif
typedef unsigned long long size;
extern "C" void *memcpy(void *, const void *, size);
extern "C" void *memmove(void *, const void *, size);
extern "C" int memcmp(const void *, const void *, size);
extern "C" void *memset(void *, int, size);
#ifdef _MSC_VER
#pragma function(memcpy, memmove, memcmp, memset)
// There is no C runtime to link.
extern "C" int _fltused = 0;
API void *memcpy(void *to, const void *from, size n) {
    for (; n; n--) ((volatile char *)to)[n - 1] = ((const char *)from)[n - 1];
    return to;
}
API void *memmove(void *to, const void *from, size n) {
    if (to < from)
        for (size i = 0; i < n; i++) ((volatile char *)to)[i] = ((const char *)from)[i];
    else
        for (; n; n--) ((volatile char *)to)[n - 1] = ((const char *)from)[n - 1];
    return to;
}
API int memcmp(const void *a, const void *b, size n) {
    for (; n; n--) if (((const char *)a)[n - 1] != ((const char *)b)[n - 1]) return 1;
    return 0;
}
API void *memset(void *to, int c, size n) {
    for (; n; n--) ((volatile char *)to)[n - 1] = (char)c;
    return to;
}
#endif

struct Item { int id, size; };
struct Row { long long key; int parts[4]; };
struct List {
    Item *items;
    int *marks;
    Row *rows;
    float *weights;
    const int *fixed;
    volatile int *ports;
    void *any;
    int count;
    unsigned top;
};

API void open_gap(List *l, int at, int n) {
    memmove(l->items + at + 1, l->items + at, n * sizeof(Item));
    l->count++;
}
API void move_top(List *l, int at, int n) {
    memmove(l->marks + l->top, l->marks + at, n * sizeof(int));
    l->count++;
}
API void copy_rows(List *l, int at, int n) {
    memcpy(l->rows + at, l->rows + n, n * sizeof(Row));
    l->count++;
}
API int same_weights(List *l, int at, int n) { return memcmp(l->weights + at, l->weights + n, n * sizeof(float)) == 0; }
API void clear_items(List *l, int at, int n) {
    memset(l->items + at, 0, n * sizeof(Item));
    l->count = at;
}
// Read from there, but never written to.
API void copy_fixed(List *l, int at, int n) {
    memcpy(l->marks + at, l->fixed + n, n * sizeof(int));
    l->count = at;
}
// Written to though the type says no.
API void break_fixed(List *l, int at, int n) {
    memcpy((void *)(l->fixed + at), l->marks + n, n * sizeof(int));
    l->count = at;
}
// `volatile`: no such function takes it.
API void copy_ports(List *l, int at, int n) {
    memcpy((void *)(l->ports + at), l->marks + n, n * sizeof(int));
    l->count = at;
}
// Counted in 32 bits, which may pass the end and start again.
API void copy_short(List *l, unsigned at, int n) {
    memcpy((char *)l->marks + at * 4, l->marks + n, n * sizeof(int));
    l->count = at;
}
// Of a size that is not the elements'.
API void copy_halves(List *l, int at, int n) {
    memcpy((char *)l->items + (long long)at * 4, l->marks + n, n * sizeof(int));
    l->count = at;
}
// What it is of nothing says.
API void copy_any(List *l, int at, int n) {
    memcpy((char *)l->any + (long long)at * 4, l->marks + n, n * sizeof(int));
    l->count = at;
}
