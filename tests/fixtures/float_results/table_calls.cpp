// Calls through a table of functions that take numbers beside integers.
// MSVC /O2 loads the table into r8 where rax holds another argument, and
// nothing in the call says whether r8 or xmm2 passes the third one.
extern "C" int _fltused = 0;

struct Object;
struct Table {
    int (*mixed)(Object *, int, float, int);
    int (*integers)(Object *, int, int, int);
    int pad[40];
    int (*long_mixed)(Object *, int, float, int, int, int, int);
    int (*widened)(Object *, int, float, int, double, int);
    int (*scaled)(Object *, float, float, int);
    int (*with_table)(Object *, const Table *, int);
};
struct Object {
    const Table *table;
    int count;
    float weight;
};

#define API extern "C" __declspec(dllexport)
int sum;

// xmm2 holds a number made here, which is stored too; r8 is untouched.
API int stored_number(Object *o, int i) {
    float f = o->weight * 2;
    o->weight = f;
    return o->table->mixed(o, i, f, 2) + 1;
}

// The same beside an integer written for the call alone: no doubt.
API int stored_beside(Object *o, int i) {
    float f = o->weight * 2;
    o->weight = f;
    return o->table->integers(o, i, i + 1, 2) + 1;
}

// xmm2 as received, r8 the table: the function reads neither as its own.
API int table_in_r8(Object *o, int i, float f) {
    return o->table->long_mixed(o, i, f, 2, 3, 4, i + 5) + 1;
}

// The function reads the number it received.
API int stored_received(Object *o, int i, float f) {
    o->weight = f;
    return o->table->long_mixed(o, i, f, 2, 3, 4, i + 5) + 1;
}

// The number is received in xmm1 and compared; edx keeps what was computed
// before the call (/O1 uses fewer registers).
#pragma optimize("s", on)
API int computed_before(Object *o, float f, float g, int k) {
    int r = k * 3 + o->count;
    if (r > 77) sum = r;
    return k + o->table->scaled(o, f, g, k) + (f > 0.5f);
}
#pragma optimize("", on)

// It passes the number received in xmm2 and, as a double, on the stack.
API int widened(Object *o, int i, float f) {
    return o->table->widened(o, i, f, 2, f, i + 5) + 1;
}

// The table itself is the second argument. The function also received a
// number in xmm1, which it stores; the table is copied into rdx for the call.
API int passes_table(Object *o, float f) {
    o->weight = f;
    return o->table->with_table(o, o->table, 7) + 1;
}

// The same through a method that the class declares.
struct Method {
    virtual int first() = 0;
    virtual int with_table(const void *, int) = 0;
    int count;
    float weight;
};
API int passes_vtable(Method *m, float f) {
    m->weight = f;
    return m->with_table(*(void **)m, 7) + 1;
}
