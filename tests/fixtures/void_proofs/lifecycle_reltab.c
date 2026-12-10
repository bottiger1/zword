// A static constructor that is also reached through a table of 32-bit
// offsets (the shape of relative vtables and relative function tables),
// whose caller reads its result. No direct call reaches it.
__attribute__((visibility("hidden"))) volatile long g_total;
__attribute__((visibility("hidden"), noinline)) long note(long v) { g_total = g_total + v; return g_total; }
__attribute__((constructor, noinline)) static long first(void) { long r = note(1); g_total = 0; return r; }

// Returns what note(2) returned: its result is the caller's.
__attribute__((constructor, noinline, used)) static long init_value(void) {
    long r = note(2);
    g_total = 0;
    return r;
}

__asm__(".section .data.rel.ro,\"aw\"\n"
        ".globl rtab\n.hidden rtab\n.p2align 2\n"
        "rtab: .long init_value - rtab\n"
        ".text\n");
extern const int rtab[];

// Calls init_value through the table and returns its result plus one.
__attribute__((visibility("default"))) long call_rel(void) {
    long (*f)(void) = (long (*)(void))((const char *)rtab + rtab[0]);
    return f() + 1;
}
