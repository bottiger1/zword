// What a call leaves in registers other than its one result, for System V.
// See README.md. Never run.
#define EX extern "C" __attribute__((noinline, noclone))
typedef unsigned long long u64;
struct Reply { double level; u64 count; };
extern "C" {
void (*hook)();
Reply (*ask)(u64);
u64 kept[16];
void fail() __attribute__((noreturn));
}
EX int above(double) { hook(); return kept[8] + 3; }

#if defined RESULTS
// The number of `ask_on` comes back in XMM0, beside the count in RAX, and
// goes on to `tell`, which takes one number.
EX Reply ask_on(u64 at) { return ask(at); }
EX void tell(double) { hook(); }
EX void ask_tell(u64 at) {
    Reply reply = ask_on(at);
    kept[3] = reply.count;
    tell(reply.level);
    kept[5] = at;
}
EX void pass_tell(double level) { kept[1] = 1; tell(level); }
#endif

// Two parameters, which the jump hands on.
EX void give(u64 a, u64 b) { ((void (*)(u64, u64))hook)(a, b); }
EX void pass_give(u64 a, u64 b) { kept[1] = 1; give(a, b); }
// Sets both registers and reads them again.
EX void give_next(double level) {
    kept[3] = above(level);
    u64 a = kept[9], b = kept[11];
    kept[5] = a;
    kept[7] = b;
    give(a, b);
    kept[0] = 1;
}

#if defined DESCRIPTOR
// RDI and RSI stay where they are over the call of the TLS descriptor.
extern "C" { extern thread_local u64 depth; thread_local u64 depth; }
EX void count_give(u64 a, u64 b) { depth = 1; give(a, b); kept[0] = 1; }
#endif

#if defined LABELS
// `goto **ip[0]` is `jmp [rax]`. The label `go` stands behind the call of a
// function that does not return, with RDI and RSI as they were received.
EX void run(u64 a, u64 b, void ***ip) {
    static void *const labels[] = {&&stop, &&go, &&one, &&two};
    if (!ip) { kept[1] = (u64)labels; return; }
    goto **ip[0];
one:
    kept[3] = 1;
    return;
stop:
    fail();
go:
    give(a, b);
    kept[4] = 1;
    return;
two:
    kept[5] = 1;
}
#endif

#if defined DECLARED
// `operator new` returns a pointer and no number: `grab` takes one integer.
EX void grab(u64 size) { ((void (*)(u64))hook)(size); }
EX void new_grab(u64 size) { kept[2] = (u64)operator new(size); grab(8); kept[0] = 1; }
EX void pass_grab(u64 size) { kept[1] = 1; grab(size * 2); }
#endif
