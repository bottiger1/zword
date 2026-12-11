/* One program and one-edit variants of it: each -DEDIT_<name> changes
   which data one function t_<name> reads or writes, nothing else. Built
   freestanding so the images hold only this code. */
#define KEEP __attribute__((noinline, used))

int va = 11, vb = 22, vc = 33;
int arr[8] = {1, 2, 3, 4, 5, 6, 7, 8};
struct triple { int x, y, z; } tri = {4, 5, 6};

KEEP int t_glob(void) {
#ifdef EDIT_glob
    return vb;
#else
    return va;
#endif
}

KEEP int t_order(void) {
#ifdef EDIT_order
    return vb - va;
#else
    return va - vb;
#endif
}

KEEP void t_store(int v) {
#ifdef EDIT_store
    vc = v;
#else
    vb = v;
#endif
}

KEEP int t_elem(void) {
#ifdef EDIT_elem
    return arr[3];
#else
    return arr[2];
#endif
}

KEEP int t_member(void) {
#ifdef EDIT_member
    return tri.z;
#else
    return tri.y;
#endif
}

static const int squares[6] = {0, 1, 4, 9, 16,
#ifdef EDIT_table
    26
#else
    25
#endif
};
KEEP int t_table(int i) { return squares[i % 6]; }

static int *const slots[2] = {
#ifdef EDIT_pointers
    &vb, &va
#else
    &va, &vb
#endif
};
KEEP int t_pointers(int i) { return *slots[i & 1]; }

KEEP int k0(int v) { return v + 3; }
KEEP int k1(int v) { return v * 5; }
KEEP int k2(int v) { return v - 7; }
KEEP int k3(int v) { return v ^ 9; }
KEEP int k4(int v) { return v | 6; }

KEEP int t_cases(int s, int v) {
    switch (s) {
    case 0: return k0(v);
#ifdef EDIT_cases
    case 1: case 4: return k1(v);
    case 2: return k2(v);
#else
    case 1: return k1(v);
    case 2: case 4: return k2(v);
#endif
    case 3: return k3(v);
    case 5: return k4(v);
    default: return -1;
    }
}

/* The initial value of a writable global only t_winit reads. */
#ifdef EDIT_winit
int gw = 6;
#else
int gw = 5;
#endif
KEEP int t_winit(void) { return gw; }

/* One initial value of a writable table. */
int wtbl[6] = {3, 1, 4, 1, 5,
#ifdef EDIT_wtbl
    10
#else
    9
#endif
};
KEEP int t_wtbl(int i) { return wtbl[i % 6]; }

/* Every use of gp becomes gq and the other way round; they start with
   other values, so every reader computes something else. */
int gp = 100, gq = 200;
#ifdef EDIT_wswap
#define P_ gq
#define Q_ gp
#else
#define P_ gp
#define Q_ gq
#endif
KEEP int t_wswap(int x) { return P_ + x; }
KEEP int u_p1(int x) { return P_ * x; }
KEEP int u_p2(int x) { return P_ - x; }
KEEP int u_q1(int x) { return Q_ ^ x; }
KEEP int u_q2(int x) { return Q_ | x; }

/* Read-only tables indexed at run time, with one value changed far from
   the start: byte 320 of 400, and byte 1600 of 2000. */
static const int big[100] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10,
    [80] =
#ifdef EDIT_big
    81,
#else
    80,
#endif
    [99] = 99};
KEEP int t_big(int i) { return big[i % 100]; }

static const int bigl[500] = {1, 2, 3, [400] =
#ifdef EDIT_bigl
    401,
#else
    400,
#endif
    [499] = 9};
KEEP int t_bigl(int i) { return bigl[i % 500]; }

/* Two writable buffers that hold the same text: a write to the other. */
char wa[8] = "hello", wb[8] = "hello";
KEEP void t_wstr(char c) {
#ifdef EDIT_wstr
    wb[0] = c;
#else
    wa[0] = c;
#endif
}
KEEP char *t_wstrr(void) {
#ifdef EDIT_wstrr
    return wb;
#else
    return wa;
#endif
}
/* A read-only table of the two buffers, in the other order. */
static char *const ptabw[2] = {
#ifdef EDIT_ptabw
    wb, wa
#else
    wa, wb
#endif
};
KEEP char *t_ptabw(int i) { return ptabw[i & 1]; }
KEEP void u_wa(char c) { wa[1] = c; }
KEEP void u_wb(char c) { wb[2] = c; }

/* Four readers of a zero global switch to another zero global; the
   writers keep theirs. */
int z1, z2;
#ifdef EDIT_maj
#define R_ z2
#else
#define R_ z1
#endif
KEEP void w1(int v) { z1 = v; }
KEEP void w2(int v) { z2 = v + 1; }
KEEP int t_maj(int x) { return R_ + x; }
KEEP int r_a(int x) { return R_ * x; }
KEEP int r_b(int x) { return R_ - x; }
KEEP int r_c(int x) { return R_ ^ x; }

/* ka and kb have the same instructions and read other globals; the call
   goes to the other one. */
int ga = 10, gb = 20;
KEEP int ka(void) { return ga; }
KEEP int kb(void) { return gb; }
KEEP int t_ucall(int x) {
#ifdef EDIT_ucall
    return kb() + x;
#else
    return ka() + x;
#endif
}

/* A table of ka and kb, in the other order. */
static int (*const utab[2])(void) = {
#ifdef EDIT_utab
    kb, ka
#else
    ka, kb
#endif
};
KEEP int t_utab(int i) { return utab[i & 1](); }

/* Functions whose rare path lies apart from the rest, as a compiler that
   splits hot and cold code puts it: t_cold's in a function of its own
   (t_cold.cold), t_coldb's in a bare block outside every function (after
   u_rare: stripped of symbols, the block looks like the end of u_rare).
   Only the rare path changes. */
int t_cold(int);
int t_coldb(int);
int u_rare(int);
__asm__(".text\n"
        ".globl t_cold\n"
        ".type t_cold, @function\n"
        "t_cold:\n"
        "  test %edi, %edi\n"
        "  js t_cold.cold\n"
        "  lea 1(%rdi), %eax\n"
        ".Lcold_back:\n"
        "  ret\n"
        ".size t_cold, .-t_cold\n"
        ".type t_cold.cold, @function\n"
        "t_cold.cold:\n"
#ifdef EDIT_cold
        "  imul $7, %edi, %eax\n"
#else
        "  lea (%rdi,%rdi,4), %eax\n"
#endif
        "  add $3, %eax\n"
        "  jmp .Lcold_back\n"
        ".size t_cold.cold, .-t_cold.cold\n"
        ".globl u_rare\n"
        ".type u_rare, @function\n"
        "u_rare:\n"
        "  mov %edi, %eax\n"
        "  ret\n"
        ".size u_rare, .-u_rare\n"
        "  int3\n"
        ".Lcoldb_rare:\n"
#ifdef EDIT_coldb
        "  imul $7, %edi, %eax\n"
#else
        "  lea (%rdi,%rdi,4), %eax\n"
#endif
#ifdef EDIT_coldi
        "  add $6, %eax\n"
#else
        "  add $5, %eax\n"
#endif
        "  jmp .Lcoldb_back\n"
        ".globl t_coldb\n"
        ".type t_coldb, @function\n"
        "t_coldb:\n"
        "  test %edi, %edi\n"
        "  js .Lcoldb_rare\n"
        "  lea 2(%rdi), %eax\n"
        ".Lcoldb_back:\n"
        "  ret\n"
        ".size t_coldb, .-t_coldb\n");

/* Two classes laid out as an Itanium C++ compiler lays them out: a
   virtual table (offset to the top, type information naming the class,
   then the slots) that a constructor stores in the object. The slot
   functions of one class have the same code as the other's. */
struct type_info_v {
    const void *vptr;
    const char *name;
};
struct object_v {
    const void *const *vptr;
};
KEEP int a_one(struct object_v *o) { return o != 0; }
KEEP int a_two(struct object_v *o) { return (o != 0) * 2; }
KEEP int b_one(struct object_v *o) { return o != 0; }
KEEP int b_two(struct object_v *o) {
#ifdef EDIT_vslot
    return (o != 0) * 3;
#else
    return (o != 0) * 2;
#endif
}
static const struct type_info_v ti_apple = {0, "6Apples"};
static const struct type_info_v ti_banana = {0, "7Bananas"};
static const struct {
    long top;
    const struct type_info_v *type;
    const void *slots[2];
} vt_apple = {0, &ti_apple, {(const void *)a_one, (const void *)a_two}},
  vt_banana = {0, &ti_banana, {(const void *)b_one, (const void *)b_two}};
KEEP void make_apple(struct object_v *o) { o->vptr = vt_apple.slots; }
KEEP void make_banana(struct object_v *o) { o->vptr = vt_banana.slots; }

/* Other readers of the same globals, so a pairing can place them. */
KEEP int u_sum(void) { return va + vb + vc + arr[0] + tri.x; }
KEEP int u_va(int v) { return v + va; }
KEEP int u_vb(int v) { return v + vb; }
KEEP void u_vc(int v) { vc = v; }

KEEP int _start_c(int s) {
    /* Called through a pointer: the caller cannot use the address it
       returns in its place. */
    char *(*volatile wstrr)(void) = t_wstrr;
    return t_glob() + t_order() + t_elem() + t_member() + t_table(s) + t_pointers(s)
        + t_cases(s, 4) + u_sum() + u_va(s) + u_vb(s) + t_winit() + t_wtbl(s) + t_wswap(s)
        + u_p1(s) + u_p2(s) + u_q1(s) + u_q2(s) + t_big(s) + t_bigl(s) + t_maj(s) + r_a(s)
        + r_b(s) + r_c(s) + t_ucall(s) + ka() * 3 + kb() * 5 + t_utab(s) + wstrr()[s]
        + t_ptabw(s)[0] + t_cold(s) + t_coldb(s) + u_rare(s);
}

void _start(void) {
    t_store(1);
    u_vc(2);
    t_wstr('a');
    u_wa('b');
    u_wb('c');
    w1(4);
    w2(5);
    _start_c(3);
    for (;;) {
    }
}
