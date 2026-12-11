/* The same entry and helper code, over another callee (in
   another object, so its code is the library's). */
int lib_entry(int x);
int my_ext(int x);
static __attribute__((noinline)) int my_helper(int x) { return my_ext(x) * 7 + (x ^ 0x77); }
__attribute__((noinline)) int my_entry(int x) { return my_helper(x) + my_helper(x + 1) * 3; }
int main(int argc, char **argv) { (void)argv; return my_entry(argc) + (COPY ? lib_entry(argc) : 0); }
