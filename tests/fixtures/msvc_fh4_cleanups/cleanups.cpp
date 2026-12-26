// FH4 tables with the runtime linked in (/MT): the language handler is the
// static __CxxFrameHandler4. Synthetic names only.
struct Lock {
    int *count;
    __declspec(noinline) Lock(int *count) : count(count) { ++*count; }
    __declspec(noinline) ~Lock() { --*count; }
};
__declspec(noinline) int work(int code) {
    if (code > 3)
        throw code;
    return code * 7;
}
// A cleanup only: every instruction of the function runs without an exception.
extern "C" __declspec(dllexport) int cleanup_only(int *count, int code) {
    Lock lock(count);
    return work(code) + 1;
}
// The same with a jump table behind the code.
extern "C" __declspec(dllexport) int cleanup_switch(int *count, int code) {
    Lock lock(count);
    switch (work(code)) {
    case 0: return work(11);
    case 1: return work(5) - 1;
    case 2: return work(9) * 3;
    case 3: return work(1) ^ 8;
    case 4: return work(4) | 16;
    case 5: return work(6) / 3;
    case 6: return work(8) << 2;
    default: return 0;
    }
}
// What the handler does decides where this one goes on.
extern "C" __declspec(dllexport) int caught(int *count, int code) {
    Lock lock(count);
    try {
        return work(code);
    } catch (int thrown) {
        *count = thrown;
    }
    return work(2) - 5;
}
