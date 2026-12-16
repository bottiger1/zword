/* A tail the layout prints again where paths meet: the `out:` tail is
 * reached from inside one arm of an `if`/`else` and from after it. Built
 * by build.sh; see README.md. */
#define X __attribute__((visibility("default")))
long table[64];

X long jn_dot(char *p, long k)
{
    char c;
    if (k) {
        c = p[1];
        if (c == 'x')
            goto out;
    } else
        c = p[0];
    if (c == '.')
        *p = 0;
out:
    table[k & 63] = (long)p;
    return k;
}
