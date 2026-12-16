/* Two libraries that both export foo, with other code (LIBK 3: la.dll,
 * 5: lb.dll); bar is la.dll's alone. */
__declspec(dllexport) int foo(int a) { return a * LIBK; }
#if LIBK == 3
__declspec(dllexport) int bar(int a) { return a + LIBK; }
#endif
