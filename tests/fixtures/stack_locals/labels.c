// Parts of functions without a frame that gcc's code enters at a label whose
// address it took, and functions of which only the address is known. Built by
// build.sh, without symbols.
//
// `cold` code goes to a part of its own (`f.cold`), with the unwind rules of a
// function. `out` may be given the address of `ext`, so a store through `ext`
// may write `s.word[1]`.

typedef unsigned long long U;

struct words {
    U word[3];
};

#define API __attribute__((visibility("default"), noinline))
#define STATIC static __attribute__((noinline))
#define COLD __attribute__((cold))
#define FAIL              \
    s.word[1] = 5;        \
    *ext = a;             \
    sum = s.word[1] * 3;  \
    __builtin_trap()

U *ext;
U sum;
U call(void *function, U a);
void use(void *);

// Hands out its labels; later calls run a program made of them. No table holds
// them.
API U threaded(void **pc, U a, U **out, struct words s) {
    if (!pc) {
        out[0] = &&add;
        out[1] = &&end;
        out[2] = &&fail;
        return 0;
    }
    *out = &s.word[1];
    goto **pc;
add:
    a = a * 5 + s.word[2];
    goto **++pc;
end:
    return a;
fail:
    COLD;
    FAIL;
}

// The labels are not next to each other in their table.
struct step {
    int cost;
    void *label;
};

API U stepped(U a, U **out, struct words s) {
    static const struct step steps[] = {{1, &&done}, {7, &&fail}};
    *out = &s.word[1];
    sum = steps[a & 1].cost;
    goto *steps[a & 1].label;
done:
    return a + 1;
fail:
    COLD;
    FAIL;
}

// Held by a table.
STATIC U held(U a, U b, U c, U d, U e, U f, U g) {
    U x = g * 3;
    use(&x);
    return x + a;
}

// gcc gives the helper the one table it is called with, and so the labels'
// addresses, which are then nowhere in the code of `resumed`.
STATIC void *picks(void *const *labels, U i) {
    sum++;
    return i & 1 ? labels[2] : labels[1];
}

API U resumed(void **pc, U a, U **out, struct words s) {
    static void *const labels[] = {&&add, &&end, &&fail};
    if (!pc[0]) {
        pc[0] = picks(labels, a);
        return 0;
    }
    *out = &s.word[1];
    goto *pc[0];
add:
    return a * 5 + s.word[2];
end:
    return a;
fail:
    FAIL;
}

// Ends in a jump to an address it is given.
STATIC U passes(U (*function)(U), U a) {
    return function(a * 3);
}

// Held by the table too, but its unwind row is next after that of
// `passes_more`:
// it could be a part of it.
STATIC U behind(U a, U b, U c, U d, U e, U f, U g) {
    U x = g * 7;
    use(&x);
    return x + a;
}

STATIC U passes_more(U (*function)(U), U a) {
    return function(a * 5);
}

// Given to `call` by `gives`; its unwind row is next after that of `held`.
STATIC U given(U a, U b, U c, U d, U e, U f, U g) {
    U x = g;
    use(&x);
    return x + a;
}

U (*const table[])(U, U, U, U, U, U, U) = {held, behind};

API U reads_table(U a) {
    return table[a](a, 1, 2, 3, 4, 5, 6) + 1;
}

API U gives(U a) {
    return call(given, a) + 1;
}

API U calls_passes(U (*function)(U), U a) {
    return passes(function, a) + passes_more(function, a);
}
