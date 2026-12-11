/* The same lookup over a table equal to the library's in its first 64
   bytes and different after them. */
unsigned lib_lookup(unsigned i);
static const unsigned my_table[24] = {
    101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116,
    917, 918, 919, 920, 921, 922, 923, 924,
};
__attribute__((noinline)) unsigned my_lookup(unsigned i) { return my_table[i % 24] * 3 + i; }
int main(int argc, char **argv) { (void)argv; return (int)(my_lookup(argc) + (COPYONLY ? 0 : lib_lookup(argc))); }
