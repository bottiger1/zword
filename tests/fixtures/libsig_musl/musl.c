/* Statically linked against musl by zig: the shipped signature sets name
 * the C library functions it calls. Never run. */
#include <stdlib.h>
#include <string.h>

__attribute__((noinline)) size_t measure(const char *text) {
    return strlen(text) + 1;
}

__attribute__((noinline)) char *twice(const char *text) {
    size_t length = strlen(text);
    char *copy = malloc(2 * length + 1);
    if (copy == NULL)
        return NULL;
    memcpy(copy, text, length);
    memcpy(copy + length, text, length);
    copy[2 * length] = 0;
    return copy;
}

int main(int argc, char **argv) {
    char *copy = twice(argv[argc - 1]);
    int result = (int)measure(copy);
    free(copy);
    return result;
}
