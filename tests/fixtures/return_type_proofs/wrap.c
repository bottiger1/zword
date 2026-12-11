/* A void wrapper that tail-calls an import is the import stub's jump. */
#include <stdio.h>

static __declspec(noinline) void say(const char *s)
{
    puts(s);
}

__declspec(dllexport) void (*say_hook)(const char *) = say;

/* Counter-case: the import's prototype for a function with a return of
   its own. */
__declspec(dllexport) int say_twice(const char *s)
{
    puts(s);
    return puts(s) + 1;
}
