// A routine of the image that only throws, called where the code after the
// call is a landing pad. Built by build.sh; see README.md.

struct Failure {
    int code;
};

struct Guard {
    ~Guard();
};

extern "C" int report(int value);

[[noreturn]] __attribute__((noinline)) static void fail(int code) { throw Failure{code}; }

[[noreturn]] __attribute__((noinline)) static void fail_twice(int code) { fail(code + 1); }

// Its landing pad only runs the guard's destructor and resumes unwinding.
[[noreturn]] __attribute__((noinline)) static void fail_guarded(int code) {
    Guard guard;
    fail(code + 2);
}

extern "C" __attribute__((visibility("default"))) int checked(int value) {
    Guard guard;
    if (value < 0)
        fail(value);
    return report(value);
}

extern "C" __attribute__((visibility("default"))) int checked_deeper(int value) {
    Guard guard;
    if (value < 0)
        fail_twice(value);
    return report(value + 1);
}

extern "C" __attribute__((visibility("default"))) int checked_guarded(int value) {
    Guard guard;
    if (value < 0)
        fail_guarded(value);
    return report(value + 2);
}
