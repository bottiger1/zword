/* Declares the callee as it once was: the code sets a second argument
   register, which the callee never reads. */
__attribute__((visibility("hidden"))) long scale(long a, long b);

__attribute__((visibility("default"))) long area(long a, long b)
{
    return scale(a + 1, b * 5) - 2;
}

/* `b` is read nowhere but in the argument the callee does not take. */
__attribute__((visibility("default"))) long side(long a, long b)
{
    return scale(a, b) - 7;
}
