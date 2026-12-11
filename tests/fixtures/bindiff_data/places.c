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

/* Other readers of the same globals, so a pairing can place them. */
KEEP int u_sum(void) { return va + vb + vc + arr[0] + tri.x; }
KEEP int u_va(int v) { return v + va; }
KEEP int u_vb(int v) { return v + vb; }
KEEP void u_vc(int v) { vc = v; }

KEEP int _start_c(int s) {
    return t_glob() + t_order() + t_elem() + t_member() + t_table(s) + t_pointers(s)
        + t_cases(s, 4) + u_sum() + u_va(s) + u_vb(s);
}

void _start(void) {
    t_store(1);
    u_vc(2);
    _start_c(3);
    for (;;) {
    }
}
