// Volatile objects of the program with names the readable text also uses for
// its own values, registers and frame. A read of one is an effect of the
// function, though nothing takes what it gives. Built by build.sh.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif

volatile int local_20, unknown_3, rax, frame, state_t, _mm_state, v7, plain;
volatile int local_table[4];

EXPORT int read_local(int a) { int t = local_20; (void)t; return a + 1; }
EXPORT int read_unknown(int a) { int t = unknown_3; (void)t; return a + 2; }
EXPORT int read_register(int a) { int t = rax; (void)t; return a + 3; }
EXPORT int read_frame(int a) { int t = frame; (void)t; return a + 4; }
EXPORT int read_type(int a) { int t = state_t; (void)t; return a + 5; }
EXPORT int read_intrinsic(int a) { int t = _mm_state; (void)t; return a + 6; }
EXPORT int read_value(int a) { int t = v7; (void)t; return a + 7; }
EXPORT int read_plain(int a) { int t = plain; (void)t; return a + 8; }
EXPORT int read_table(int a) { int t = local_table[2]; (void)t; return a + 9; }
