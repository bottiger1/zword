// Exceptions and split functions for the cold-part tests.
struct Guard {
    int *slot;
    explicit Guard(int *s) : slot(s) { ++*slot; }
    ~Guard() { --*slot; }
};

struct Failure {
    int code;
};

__attribute__((noinline)) int checked(int value) {
    if (value < 0)
        throw Failure{value};
    return value * 3;
}

__attribute__((noinline, cold)) void report(int *counter, int value) {
    counter[1] += value;
}

int depth;

__attribute__((noinline)) int cleaned(int value) {
    Guard outer(&depth);
    Guard inner(&depth);
    int first = checked(value);
    int second = checked(value + first);
    return first + second;
}

__attribute__((noinline)) int guarded(int value, int *counter) {
    Guard guard(&depth);
    try {
        return checked(value);
    } catch (const Failure &failure) {
        report(counter, failure.code);
        return -1;
    }
}

__attribute__((noinline)) int unlikely_path(int value, int *counter) {
    Guard guard(&depth);
    if (__builtin_expect(value == 12345, 0)) {
        report(counter, value);
        counter[2] = checked(value + 1);
    }
    return checked(value) + counter[0];
}

extern "C" int run(int value, int *counter) {
    return cleaned(value) + guarded(value, counter) + unlikely_path(value, counter);
}
