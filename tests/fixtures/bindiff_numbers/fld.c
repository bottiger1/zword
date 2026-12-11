/* A field and an element read behind a named global. -DF=b|c: the field
   f_fld reads; -DI=2|3: the element f_idx reads; f_two reads two fields. */
#ifdef _MSC_VER
#define KEEP __declspec(dllexport) __declspec(noinline)
#else
#define KEEP __attribute__((noinline, visibility("default")))
#endif
#ifndef F
#define F b
#endif
#ifndef I
#define I 2
#endif
struct S { int a, b, c, d; };
struct S gs = {1, 2, 3, 4};
int garr[8] = {10, 11, 12, 13, 14, 15, 16, 17};
KEEP int f_fld(void) { return gs.F; }
KEEP int f_idx(void) { return garr[I]; }
KEEP int f_two(void) { return gs.a * 7 + gs.F; }
#ifdef MAIN
#include <stdio.h>
int main(void) { printf("%d %d %d\n", f_fld(), f_idx(), f_two()); return 0; }
#endif
