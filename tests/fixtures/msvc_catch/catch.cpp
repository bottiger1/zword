// Synthetic names only, nothing from the reference images.
// Calls a try region guards, whose exceptions a catch of the same function
// handles: the runtime resumes the function at the catch's continuation
// with the preserved registers as they were at the call that threw.
typedef int (*step_fn)(int);

extern "C" __declspec(dllexport) int guarded_step(step_fn step, int value) {
    int result;
    try {
        result = step(value);
    } catch (...) {
        result = -1;
    }
    return result;
}

// A flag computed before the guarded call and read after it on both paths:
// kept in a preserved register across the call.
extern "C" __declspec(dllexport) int guarded_flag(step_fn step, int a, int b) {
    bool same = a == b;
    int result = 0;
    try {
        result = step(a);
    } catch (...) {
        return same ? 2 : 3;
    }
    return same ? result : -result;
}

// No try region: nothing guards the call.
extern "C" __declspec(dllexport) int plain_step(step_fn step, int value) {
    return step(value) + 1;
}
