// Variables kept in the frame (volatile) that a function's body and its
// catch handlers set and read.
typedef unsigned long u64;
extern "C" u64 may(u64 value);
extern "C" void drop(u64 value);

// The handler sets what the body returns.
extern "C" u64 handed(u64 a) {
    volatile u64 kept = 1;
    try {
        may(a);
    } catch (int v) {
        kept = (u64)v + 5;
    }
    return kept * 2 + 1;
}

// The handler alone uses `own`.
extern "C" u64 own(u64 a) {
    try {
        a = may(a);
    } catch (int v) {
        volatile u64 own = (u64)v * 3;
        drop(1);
        a = own + 2;
    }
    return a;
}

// The body sets the variable again before it reads it.
extern "C" u64 again(u64 a) {
    volatile u64 kept = 1;
    try {
        may(a);
    } catch (int v) {
        kept = (u64)v + 5;
    }
    kept = a + 9;
    drop(a);
    return kept;
}

// Nothing but the handler reads what the body sets.
extern "C" u64 read(u64 a) {
    volatile u64 kept = a * 3;
    try {
        a = may(a);
    } catch (int v) {
        a = kept + (u64)v;
    }
    return a;
}

// The handler of the inner try sets what the handler of the outer one
// reads when the call in between throws.
extern "C" u64 nested(u64 a) {
    volatile u64 kept = 1;
    try {
        try {
            may(a);
        } catch (int v) {
            kept = (u64)v + 20;
            may(a + 1);
            kept = 3;
        }
    } catch (long v) {
        return kept + (u64)v * 100;
    }
    return 7;
}
