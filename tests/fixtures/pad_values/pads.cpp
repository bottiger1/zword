// Landing pads that read a 32-bit value the body joined from two paths.
typedef unsigned u32;
extern "C" u32 may(u32 value);
extern "C" void drop(u32 value);
extern "C" u32 table[64];

struct Guard {
    u32 value;
    explicit Guard(u32 value) : value(value) {}
    ~Guard() { drop(value); }
};

// `b` lives in one preserved register throughout. Only the inner calls read
// it as a 64-bit address part (`lea edi, [rbp+5]`); the last call, whose
// exceptions reach the same cleanup, runs whether they did or not.
extern "C" u32 sometimes(u32 a, u32 b) {
    if (may(a) > 71)
        table[b & 63] = b;
    else
        b ^= a;
    Guard guard(b);
    if (may(1) > 200) {
        may(b + 5);
        may(b + 4);
    }
    return may(2) + a;
}

// The same with every call the cleanup guards behind those reads.
extern "C" u32 always(u32 a, u32 b) {
    if (may(a) > 71)
        table[b & 63] = b;
    else
        b ^= a;
    Guard guard(b);
    u32 sum = may(b + 5);
    if (sum > 200)
        sum += may(b + 4);
    return sum + may(2) + a;
}

extern "C" void drop_pair(u32 first, u32 second);

struct Pair {
    u32 first, second;
    Pair(u32 first, u32 second) : first(first), second(second) {}
    ~Pair() { drop_pair(first, second); }
};

// The cleanup reads the `b` of before. The text keeps that value in a
// variable of its own only when `b` changes, behind the calls that throw.
extern "C" u32 kept(u32 a, u32 b) {
    if (may(a + 1) > 200) {
        Pair pair(2, b);
        a = may(a);
        b = may(3);
        b += table[0];
    }
    return a ^ may(b);
}
