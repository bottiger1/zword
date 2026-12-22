/* own_call.c: a library whose calls to its own exported functions go
   through its PLT (or, built with -fno-plt, its GOT), since another module
   may interpose them. EDIT=2: o_f moves to own_call_lib.c, imported, with
   the same body. own_call_v1.map puts o_f in version node V1 and
   own_call_v2.map in V2. c_f calls o_f; c_g calls o_g, which no build
   changes. */
#define N __attribute__((noinline))
#ifndef EDIT
#define EDIT 1
#endif
#if EDIT == 2
extern int o_f(int);
#else
N int o_f(int x) { return x * 7 + 1; }
#endif
N int o_g(int x) { return x * 7 + 2; }
N int c_f(int x) { return o_f(x) + o_f(x + 1) * 3; }
N int c_g(int x) { return o_g(x) - o_g(x - 1) * 5; }
