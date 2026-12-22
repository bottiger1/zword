/* bn_at reads any of eight names; bn_third reads one entry, where the table seems to end without a symbol table. */
static const char *const bn_name[8] = {"zero", "one", "two", "three", "four", "five", "six", "seven"};
const char *bn_at(unsigned i) { return bn_name[i & 7]; }
const char *bn_third(void) { return *(const char *const volatile *)&bn_name[3]; }
