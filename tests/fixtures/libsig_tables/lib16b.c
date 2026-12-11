/* Another object's static function of the same name. */
static __declspec(noinline) int helper(int x) { return x * 1000 - 99999 + (x >> 4) * 3; }
__declspec(noinline) int lib_b(int x) { return helper(x) + helper(x + 2) * 3; }
