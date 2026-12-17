/* Code and data the linker removes. Built with -ffunction-sections and
   -fdata-sections, ld.lld --gc-sections drops the unreferenced hidden
   `unused_scale` and `unused_level`; their DWARF entries stay, with the
   address 0 in place of the code and data that are gone. */
#define API __attribute__((visibility("default")))
#define HIDDEN __attribute__((visibility("hidden")))

HIDDEN int unused_level = 7;
HIDDEN int unused_scale(int x, int y) { return x * unused_level + y; }

API int kept_level = 3;
API long kept_sum(long a, long b, long c) { return a + b * c + kept_level; }
