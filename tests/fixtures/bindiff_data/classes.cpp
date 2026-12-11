/* Classes (one with a name of two letters) whose virtual functions are twins: the same instructions
   reading other globals, so without names only the slots of their
   virtual tables tell them apart. Built as a shared library with no
   C++ runtime. Edits (-DEDIT_x): vins (a virtual inserted in the middle
   of Shape's table and the last one removed, so the slots after it
   shift), vswap (two of Shape's bodies trade places), ops (an exported
   table of function pointers, which the code loads through the GOT, has
   its two entries swapped). */
#define N __attribute__((noinline))
/* The entry points stay exported whatever the default visibility. */
#define API extern "C" __attribute__((visibility("default")))

inline void *operator new(decltype(sizeof 0), void *where) noexcept { return where; }

int g1 = 1, g2 = 2, g3 = 3, g4 = 4, g5 = 5;

struct Shape {
#ifdef EDIT_vins
    virtual int area(int x);
    virtual int edge(int x);
    virtual int side(int x);
    virtual int turn(int x);
#else
    virtual int area(int x);
    virtual int side(int x);
    virtual int turn(int x);
    virtual int fold(int x);
#endif
    virtual ~Shape();
};

N int Shape::area(int x) { return g1 * x + 3; }
#ifdef EDIT_vswap
N int Shape::side(int x) { return g3 * x + 3; }
N int Shape::turn(int x) { return g2 * x + 3; }
#else
N int Shape::side(int x) { return g2 * x + 3; }
N int Shape::turn(int x) { return g3 * x + 3; }
#endif
#ifdef EDIT_vins
N int Shape::edge(int x) { return g5 * x + 3; }
#else
N int Shape::fold(int x) { return g4 * x + 3; }
#endif
Shape::~Shape() {}

struct Ox {
    virtual int grow(int x);
    virtual int seed(int x);
    virtual ~Ox();
};
N int Ox::grow(int x) { return g4 * x + 3; }
N int Ox::seed(int x) { return g5 * x + 3; }
Ox::~Ox() {}

API Shape *make_shape(void *where) { return new (where) Shape; }
API Ox *make_ox(void *where) { return new (where) Ox; }
API int call_shape(Shape *shape, int x) { return shape->area(x) + shape->side(x); }
API int call_ox(Ox *ox, int x) { return ox->grow(x) + ox->seed(x); }

N int op_a(int x) { return x + 1; }
N int op_b(int x) { return x + 2; }
#ifdef EDIT_ops
API int (*ops[2])(int) = {op_b, op_a};
#else
API int (*ops[2])(int) = {op_a, op_b};
#endif
API int t_ops(int i, int x) { return ops[i & 1](x); }
