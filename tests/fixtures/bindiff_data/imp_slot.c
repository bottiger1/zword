/* The address of an import slot, taken and returned (MSVC): SLOT 1 names
 * foo's slot, 2 bar's. With ONE, each build imports only the function
 * whose slot it names, so both builds hold one slot at one address;
 * without, both are imported and f_keep calls both. residue_imp_lib.c
 * gives la.dll. */
__declspec(dllimport) int foo(int a);
__declspec(dllimport) int bar(int a);
#if SLOT == 1
extern void *__imp_foo;
#define TAKEN __imp_foo
#else
extern void *__imp_bar;
#define TAKEN __imp_bar
#endif
#ifdef ONE
#if SLOT == 1
__declspec(dllexport) int f_keep(void) { return foo(1); }
#else
__declspec(dllexport) int f_keep(void) { return bar(1); }
#endif
#else
__declspec(dllexport) int f_keep(void) { return foo(1) + bar(1); }
#endif
__declspec(dllexport) void **f_addr(void) { return &TAKEN; }
