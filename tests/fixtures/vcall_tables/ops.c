/* C objects whose first field points at their operations table, for
 * tests/onecall.rs. Built with the Microsoft compiler (build_msvc.sh); the
 * table a call is made through is also a real argument here. The image is
 * never run. */
#define EXPORT __declspec(dllexport)

struct obj;
struct ops {
    long (*run)(struct obj *, const struct ops *);
    long (*stop)(struct obj *, const struct ops *, int);
};
struct obj {
    const struct ops *ops;
    int state;
};

/* `mov rax, [rcx]; mov rdx, rax; call [rax]`: the table in RDX, nothing
 * after it. */
EXPORT long op_run(struct obj *o) { long r = o->ops->run(o, o->ops); return r + 1; }

/* `mov rax, [rcx]; mov r8d, edx; mov rdx, rax; call [rax + 8]`: R8 is set
 * for the call, so the table in RDX is an argument. */
EXPORT long op_stop(struct obj *o, int k) {
    const struct ops *t = o->ops;
    long r = t->stop(o, t, k);
    return r * 2;
}

/* The object assigned again in the loop after the table is read. */
EXPORT long op_loop(struct obj **v, int n) {
    long s = 0;
    struct obj *o = v[0];
    const struct ops *t = o->ops;
    for (int i = 0; i < n; i++) {
        s += t->stop(o, t, i);
        o = v[i + 1];
    }
    return s;
}

struct holder {
    struct obj *o;
};

void (*volatile op_hook)(void);

/* The object read again from memory after a call that may change it:
 * the table need not be the object's that the call passes. */
EXPORT long op_reread(struct holder *h) {
    const struct ops *t = h->o->ops;
    op_hook();
    return t->run(h->o, t);
}

int _fltused = 0;
