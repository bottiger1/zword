/* own_got_def.c: the definitions for own_got.c. EDIT=2 changes o_f's
   body. */
#ifndef EDIT
#define EDIT 1
#endif
#if EDIT == 2
int o_f(int x) { return x * 9 + 1; }
#else
int o_f(int x) { return x * 7 + 1; }
#endif
int o_g(int x) { return x * 7 + 2; }
int o_n = 5;
