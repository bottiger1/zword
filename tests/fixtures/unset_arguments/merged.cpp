// `halt` stands for two functions of the same code that a linker merged, of
// which one takes a number beside `at`. See README.md. Never run.
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
typedef unsigned long long u64;
typedef void Halt(u64 at);
typedef void Drop(u64 at, u64 number);
extern "C" {
__declspec(dllexport) Halt *hook;
__declspec(dllexport) u64 kept[16];
}
EX void halt(u64 at) { hook(at); }
// RDX is unset at the second call.
EX void halt_twice(u64 at) { halt(at); halt(at + 1); kept[0] = 1; }
// The register of the number is read again before the call.
EX void drop_next(u64 at) {
    u64 number = kept[at];
    kept[2] = number;
    ((Drop *)halt)(at, number);
    kept[3] = 1;
}
// A branch stands between.
EX void drop_some(u64 at) {
    u64 number = kept[at] + 3;
    if (kept[4]) kept[5]++;
    ((Drop *)halt)(at, number);
    kept[3] = 1;
}
// Hands on what it received.
EX void pass_drop(u64 at, u64 number) { kept[6]--; ((Drop *)halt)(at + 1, number); }
// Its unwind data ends the code `pass_drop`, which has none, stands in.
EX void stop_last(u64 at) { halt(at); kept[7] = 1; }
