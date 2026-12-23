// Members reached by computed indices, through globals and loaded pointers.
// See README.md.
#include <stdint.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#else
#define NOINLINE __attribute__((noipa))
#endif
#define API extern "C" NOINLINE

enum Mode { MODE_IDLE = 3, MODE_WALK = 5, MODE_RUN = 9 };
struct Vec { float x, y, z; };
struct Item { struct Item *next; int64_t key; int serial; Mode mode; Vec at; int spare; };
struct Table {
    int count;
    int first;
    Item entries[64];
    int grid[6][7];
    Vec spots[4][5];
    Item *slots[16];
    Item **pages;
    int used;
};
struct Base { int kind; Vec origin; Table *table; };
struct Actor : Base { int64_t id; Mode mode; float speed; };

#ifdef _MSC_VER
extern "C" int _fltused = 0;
#define HIDDEN
#else
#define HIDDEN __attribute__((visibility("hidden")))
#endif
HIDDEN Table *g_table;
HIDDEN Item *g_items;
HIDDEN Actor *volatile g_actor;

API int by_index(Table *t, uint64_t i) { return t->entries[i].serial; }
API int64_t by_int(Table *t, int i) { return t->entries[i].key; }
API int grid_at(Table *t, uint64_t i, uint64_t j) { return t->grid[i][j]; }
API int grid_next(Table *t, uint64_t i, uint64_t j) { return t->grid[i + 1][j]; }
API float spot_y(Table *t, uint64_t i, uint64_t j) { return t->spots[i][j].y; }
API int64_t slot_key(Table *t, uint64_t i) { return t->slots[i]->key; }
API int64_t page_key(Table *t) { return t->pages[t->used]->key; }
API int global_serial(uint64_t i) { return g_table->entries[i].serial; }
API int64_t global_key(uint64_t i) { return g_items[i].key; }
API int base_first(Actor *a) { return a->table->first + a->kind; }
API void set_spot(Table *t, uint64_t i, uint64_t j) {
    t->spots[i][j].x = 1.0f;
    t->spots[i][j].z = -2.5f;
}
API int64_t take(Table *t, uint64_t i) {
    Item *e = &t->entries[i];
    if (e->serial < 7) return e->key;
    e->serial = 0;
    e->key += 3;
    return e->spare;
}

// The code reads the bytes by another type than the members have.
API uint8_t low_byte(Table *t, uint64_t i) { return (uint8_t)t->grid[0][i]; }
API uint32_t bits_of(Table *t, uint64_t i) { return *(uint32_t *)&t->spots[0][i].y; }
API int64_t two_ints(Table *t, uint64_t i) { return *(int64_t *)&t->grid[i][0]; }

// Rows counted from 1: the constant of the address lies before the array, in
// `pad`, or in the array before it.
struct Cache {
    int64_t owner;
    short pad[32];
    int seen[102][3];
    Vec at[102][3];
    int tail;
};
API int seen_before(Cache *c, uint64_t i, uint64_t slot) { return c->seen[i - 1][slot]; }
API float at_before(Cache *c, uint64_t i, uint64_t slot) {
    Vec *v = &c->at[i - 1][slot];
    return v->x * v->y - v->z;
}
API void put_before(Cache *c, uint64_t i, uint64_t slot, float x) {
    Vec *v = &c->at[i - 1][slot];
    v->x = x;
    v->z = x;
}
// `(&p->x)[i]` is no member of an array.
struct Spot { float x, y, z, more[8]; };
API float component(Spot *p, uint64_t i) { return (&p->x)[i]; }
struct Twin { int a[64]; int b[64]; };
API int second_before(Twin *t, uint64_t i) { return t->b[i - 1]; }
API int second(Twin *t, uint64_t i) { return t->b[i]; }

// Another member lies where the constant points, and its elements divide what
// is added: `few[i * 8]`, `flat[i * 4 + 63]`.
struct Cell { int64_t q; int k; int v[5]; };
struct Pack { int64_t n; int few[8]; int more[8]; Cell cells[8]; };
API int cell_before(Pack *p, uint64_t i) { return p->cells[i - 2].k; }
struct Matrix { float flat[64]; float rows[8][3]; int64_t n; uint8_t marks[8][3]; };
API float diagonal(Matrix *m, uint64_t i) { return m->rows[i][i - 1]; }
// Single bytes, where either of the values may be read as the pointer.
HIDDEN Matrix *g_matrix;
API int mark(uint64_t i, uint64_t k) { return g_matrix->marks[i][k - 1]; }

// The table holds base classes; what is loaded is used as the derived one.
struct Handle { int64_t id; };
struct Thing : Handle { int state; Thing *peer; uint8_t flag; };
struct Entry { Handle *thing; int serial; };
struct List { int64_t count; Entry entries[128]; };
HIDDEN List *g_list;
API int touch(Thing *t, int n) { t->state += n; return t->state; }
API int walk(uint64_t i, int n) {
    Thing *t = static_cast<Thing *>(g_list->entries[i].thing);
    if (!t || t->flag == 3) return 0;
    return touch(t, n) + t->state;
}

// A constructor of the Microsoft x64 ABI returns `this`.
struct Node {
    int64_t key;
    Node *next;
    NOINLINE Node(int64_t k) : key(k), next(0) {}
};
inline void *operator new(decltype(sizeof(0)), void *p) { return p; }
API Node *make(void *p, int64_t k) { return p ? new (p) Node(k) : 0; }
HIDDEN Node *g_node;
API int64_t keep(void *p, int64_t k) {
    Node *n = p ? new (p) Node(k) : 0;
    g_node = n;
    return n ? n->key + k : k;
}
