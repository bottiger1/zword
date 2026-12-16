/* Three builds (BUILD 0: S, the shared build; 1: X; 2: Y). f_imp calls
 * foo, imported from la.dll in S and X and from lb.dll in Y: its own
 * instructions are the same in X and Y, its callee is not. f_bar calls
 * bar from la.dll in every build: its change is made the same way. */
__declspec(dllimport) int foo(int a);
__declspec(dllimport) int bar(int a);
__declspec(dllexport) __declspec(noinline) int f_imp(int a) { return foo(a) + (BUILD == 0 ? 1 : 2); }
__declspec(dllexport) __declspec(noinline) int f_bar(int a) { return bar(a) + (BUILD == 0 ? 1 : 2); }
