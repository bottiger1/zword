// Cleanups and a catch whose landing pads end in a call to an unwinder
// routine linked into the image (resume.s), which a stripped image does
// not name.
struct Guard {
    int *slot;
    explicit Guard(int *s) : slot(s) { ++*slot; }
    ~Guard() { --*slot; }
};

struct Failure {
    int code;
};

int depth;

__attribute__((noinline)) int checked(int value) {
    if (value < 0)
        throw Failure{value};
    return value * 3;
}

#define CLEANED(n)                                                             \
    __attribute__((noinline)) int cleaned_##n(int value) {                     \
        Guard guard(&depth);                                                   \
        return checked(value + n) ^ n;                                         \
    }

CLEANED(1)
CLEANED(2)
CLEANED(3)
CLEANED(4)
CLEANED(5)
CLEANED(6)
CLEANED(7)
CLEANED(8)
CLEANED(9)

__attribute__((noinline)) int guarded(int value, int *counter) {
    Guard guard(&depth);
    try {
        return checked(value);
    } catch (const Failure &failure) {
        counter[0] += failure.code;
        return -1;
    }
}

extern "C" int run(int value, int *counter) {
    return cleaned_1(value) + cleaned_2(value) + cleaned_3(value) + cleaned_4(value) +
           cleaned_5(value) + cleaned_6(value) + cleaned_7(value) + cleaned_8(value) +
           cleaned_9(value) + guarded(value, counter);
}
