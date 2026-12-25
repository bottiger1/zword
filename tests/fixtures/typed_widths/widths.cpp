// Integers whose width decides what a line of the text computes: a switch on
// a narrow value, a returned address with an index of 32 bits, an element
// written after the counter went on, and members of a returned reference.
#ifdef _MSC_VER
#define NI static __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
#else
#define NI static __attribute__((noinline, noclone))
#define EX extern "C" __attribute__((visibility("default")))
#endif
typedef unsigned int u32;
typedef long long i64;

struct Cell {
    int key;
    u32 mark;
    short low;
    unsigned char kind;
    signed char step;
    int pair[2];
    i64 total;
};

struct Rows {
    int count;
    int last;
    int slots[8];
    char name[16];
    u32 start;
    int *data;
    Cell *cells;
};

int g_calls;
Cell g_cells[6];
Cell *g_row = g_cells;
Rows g_all = {5, 5, {1, 2, 3}, "", 9, 0, g_cells};
Rows *g_rows = &g_all;

NI u32 pick(u32 seed, u32 step) {
    g_calls++;
    return seed * step + (seed >> 3);
}
NI int add(int a, int b) {
    g_calls += b;
    return a * 5 - (b >> 1);
}
NI int sub(int a) {
    g_calls -= a;
    return a * 3;
}
NI Cell &cell(Rows *r, int i) {
    g_calls += 2;
    return r->cells[i];
}
NI void touch(Cell *c, int k) {
    c->key += k;
    c->total -= k;
}

// `case 0` is taken for 0x100 as well.
#ifdef _MSC_VER
#pragma optimize("t", on)
#endif
EX int narrow_switch(Rows *r, int k) {
    u32 v = pick(r->start, (u32)k);
    switch ((unsigned char)v) {
    case 0: return 7;
    case 1: return add(k, 1);
    case 2: return sub(5);
    case 3: return add(k, k) + 1;
    case 4: return 99;
    case 5: return g_calls;
    case 6: return add(3, 4);
    case 7: return sub(9);
    }
    return add((int)v, 1);
}
#ifdef _MSC_VER
#pragma optimize("", on)
#endif

// For n = 1, m = 3 the address is 8 bytes before `p`.
EX int *address_back(int *p, int n, int m) { return p + (n - m); }
EX int *member_back(Rows *r, int k) { return r->data + (k - r->count); }
EX char *name_back(Rows *r, int k) { return r->name + (k - r->count); }
// g++ names these types `short unsigned int`, `long long unsigned int`,
// `long int`: the address is as whole behind each. No two bodies are the
// same, which g++ would merge.
EX unsigned short *short_back(unsigned short *p, int n, int m) { return p + (n - m); }
EX const short *const_back(const short *p, int n, int m) { return p + (m - n); }
EX unsigned short *const *rows_back(unsigned short **p, int n, int m) { return p + (n - m); }
EX unsigned char *byte_back(unsigned char *p, int n, int m) { return p + (n - m); }
EX signed char *signed_back(signed char *p, int n, int m) { return p + (m - n); }
EX unsigned long long *wide_back(unsigned long long *p, int n, int m) { return p + (m - n); }
EX long *long_back(long *p, int n, int m) { return p + (m * 3 - n); }
EX unsigned long *ulong_back(unsigned long *p, int n, int m) { return p + (n * 3 - m); }
// The low half is all these have.
EX unsigned short short_number(int n, int m) { return (unsigned short)(n - m); }
EX int number_back(int n, int m) { return n - m; }

// The element is that of `i` before the counter went on.
EX int count_down(Rows *r, int k) {
    int z = r->last / 7 + k;
    for (int i = 1; i < 9; i++) {
        g_rows->cells[i - 3].mark = (u32)(i * 3);
        g_calls += g_rows->cells[i - 3].step >> 1;
        g_cells[i - 3].low = (short)(g_calls << 13);
        if (r->last > 2) break;
    }
    for (int i = r->count - 1; i >= 0; i--) {
        g_calls += g_row[i].key >> 1;
        touch(&g_cells[i], i);
        g_row[i].pair[0] = z;
    }
    return z + g_rows->slots[k & 3];
}

// A member of what a reference is to.
EX void by_reference(Rows *r, int i, int v) {
    cell(r, i).mark = (u32)v;
    cell(r, i + 1).step = (signed char)v;
}
