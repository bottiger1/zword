// Calls that pass string literals from a PE i386 image: a sweep row and a
// one-call decompile of each function print the same text.
// Freestanding: no C runtime is linked.
#define ZW_EXPORT __declspec(dllexport)
#define ZW_LOCAL __attribute__((noinline))

static volatile int zw_sink;

ZW_LOCAL int say(const char *text, int n) {
    int length = 0;
    while (text[length]) {
        zw_sink = text[length] + n;
        length++;
    }
    return length;
}

ZW_LOCAL void __attribute__((stdcall)) note(int code, const char *text) {
    zw_sink = code + text[0];
}

ZW_EXPORT int greet(int n) {
    note(n, "runtime error %d\n");
    return say("hello %d\n", n) + say("bye\n", n + 1);
}

int __stdcall DllMainCRTStartup(void *module, unsigned reason, void *reserved) {
    (void)module;
    (void)reserved;
    return greet((int)reason) != 0;
}
