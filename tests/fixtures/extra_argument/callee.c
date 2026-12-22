/* Reads one argument register. */
__attribute__((visibility("hidden"))) long scale(long a);

long scale(long a)
{
    return a * a + 3;
}
