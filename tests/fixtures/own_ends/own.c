// A program's own library: its functions have the names of ones that end the program, and return.
#include "ends.h"
API int seen;
API void terminate(int code) { seen += code; }
API void err(int code) { seen -= code; }
API void errx(int code) { seen ^= code; }
API void error(int status, int number, const char *format, ...) { seen = status + number + (format != 0); }
#ifdef _WIN32
API void ExitThread(int code) { seen = code; }
#endif
