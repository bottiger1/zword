// One function with a call-site table larger than 4 KiB: every call has
// a landing pad of its own, which destroys the guards made before it.
struct Guard {
    int *slot;
    explicit Guard(int *s) : slot(s) { ++*slot; }
    ~Guard() { --*slot; }
};

int depth;

__attribute__((noinline)) int step(int value);

#define S(n)                                                                   \
    Guard g##n(&depth);                                                        \
    value = step(value + 0x##n);
#define X10(n) S(n##0) S(n##1) S(n##2) S(n##3) S(n##4) S(n##5) S(n##6) S(n##7) S(n##8) S(n##9)
#define X100(n)                                                                \
    X10(n##0) X10(n##1) X10(n##2) X10(n##3) X10(n##4) X10(n##5) X10(n##6) X10(n##7) X10(n##8) \
        X10(n##9)

int many(int value) {
    X100(1) X100(2) X100(3) X100(4) X100(5) X100(6) X100(7) X100(8) X100(9) X100(a) X100(b)
        X100(c)
    return value;
}
