/* Functions the C runtime calls from the startup tables (.CRT$XCU through
   _initterm, .CRT$XIU through _initterm_e) and from atexit and _onexit,
   built by cl as a /MD DLL and a /MT EXE. */
#include <stdlib.h>
#define EXPORT __declspec(dllexport)
typedef void (__cdecl *PVFV)(void);
typedef int (__cdecl *PIFV)(void);
volatile int g, h;
int ok, ok2;
/* void in .CRT$XCU: void. */
static void xc_void(void) { g = 1; }
/* int cast into .CRT$XCU: its code computes a result, which stays. */
static int xc_int(void) { h = g + 2; return g * 7 + 1; }
/* int in .CRT$XIU: _initterm_e reads it. */
static int xi_load(void) { return ok; }
/* void given to atexit: void. */
static void ax_void(void) { h = 7; }
/* int given to _onexit. */
static int ox_load(void) { return ok2; }
/* void in .CRT$XCU and also called directly: its callers decide. */
static __declspec(noinline) void xc_called(void) { h = 3; }
static void reg(void) { atexit(ax_void); _onexit(ox_load); }
#pragma section(".CRT$XCU", read)
#pragma section(".CRT$XIU", read)
__declspec(allocate(".CRT$XCU")) PVFV p1 = xc_void;
__declspec(allocate(".CRT$XCU")) PVFV p2 = (PVFV)xc_int;
__declspec(allocate(".CRT$XCU")) PVFV p3 = reg;
__declspec(allocate(".CRT$XCU")) PVFV p4 = xc_called;
__declspec(allocate(".CRT$XIU")) PIFV p5 = xi_load;
#ifdef EXE
int main(void) { xc_called(); return g; }
#else
EXPORT int again(void) { xc_called(); return g; }
#endif
