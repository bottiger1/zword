// The classes with debug information. A call of an object's own function
// goes straight to it, with the address the function is called with.
#include "bases.h"
#define API extern "C" __declspec(dllexport)
API int use_right(Both *both) { return both->Both::right(3) + 1; }
API void use_set(Both *both) { both->Both::set(4); both->d0++; }
API int use_plain(Both *both) { return both->plain(5) + 1; }
API int use_left(Only *only) { return only->Only::left(6) + 1; }
API void use_below(Below *below) { below->Below::set(8); below->d0++; }
API void make(void **to, int k) {
    static Both both; static Below below; static Shared shared; static Only only;
    to[0] = &both; to[1] = &below; to[2] = &shared; to[3] = &only;
}
