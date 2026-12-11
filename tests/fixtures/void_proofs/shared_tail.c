/* obj_init is a leaf: no unwind entry and no name in the stripped DLL, so
   the jump init_all ends with reads as a jump into init_all's own code. */
struct obj { int a, b; };

__attribute__((noinline)) static struct obj *obj_init(struct obj *o, int v)
{
    o->a = v;
    o->b = -1;
    return o;
}

struct obj g1, g2, g3;

/* Returns nothing; its last call becomes a jump to obj_init, whose RAX
   (obj_init's own result) is what init_all leaves. */
__declspec(dllexport) void init_all(void)
{
    obj_init(&g1, 0);
    obj_init(&g2, 1);
    obj_init(&g3, 2);
}
