// Functions that call others and then jump to one more with what they
// received: the compiler keeps the parameter in a register of its own over the
// calls and moves it back for the jump.
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
#else
#define NOINLINE __attribute__((noinline, noclone, noipa))
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif

extern "C" {

volatile int total;

NOINLINE void note(int value) { total += value; }

// Reads both of its arguments.
NOINLINE int base(int *self, int *other) { return self[1] * 3 + *other; }

// Reads the first one only.
NOINLINE int first(int *self) { return self[2] - 5; }
}

// The jump's callee reads `other`: a parameter of this function too.
EXPORT int hands_on(int *self, int *other) {
    note(7);
    return base(self, other);
}

// The callee is not known: `other` may be one of its arguments.
EXPORT int hands_on_unknown(int *self, int *other, int (**table)(int *, int *)) {
    int (*target)(int *, int *) = table[2];
    note(8);
    return target(self, other);
}

// Two calls take `other`, the jump does not: nothing but what the callee
// reads may say how many arguments it has.
EXPORT int keeps(int *self, int *other) {
    note(*other);
    note(other[1]);
    return first(self);
}

// A slot of its own object: the callee is loaded after the call.
struct Table {
    int (**slots)(Table *, int *);
    int field;
};
EXPORT int through_table(Table *self, int *other) {
    note(9);
    return self->slots[3](self, other);
}

// `other` is moved into place before the branch, for the call on one of its
// sides; the other side jumps to a function that takes one argument.
EXPORT int one_side(int *self, int *other) {
    note(6);
    if (self[3] > 4)
        return base(self, other);
    return first(self);
}

// The division needs the register of `more`; nothing writes that of `other`.
struct Wide {
    int (**slots)(Wide *, int *, int *);
    int field, by;
};
EXPORT int divides(Wide *self, int *other, int *more) {
    if (self->field / self->by > 3)
        return 0;
    return self->slots[3](self, other, more);
}
