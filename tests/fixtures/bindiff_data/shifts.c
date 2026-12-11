/* A structure that gains a member at the front (EDIT_field): every
 * function that reads a later member reads it 8 bytes further on. */

struct record {
#ifdef EDIT_field
    long added;
#endif
    long id;
    long size;
    long flags;
    long owner;
    long count;
    long limit;
};

__attribute__((noinline)) long record_id(struct record *r) { return r->id * 3 + 1; }
__attribute__((noinline)) long record_size(struct record *r) { return r->size * 5 + 2; }
__attribute__((noinline)) long record_flags(struct record *r) { return r->flags * 7 + 3; }
__attribute__((noinline)) long record_owner(struct record *r) { return r->owner * 9 + 4; }
__attribute__((noinline)) long record_count(struct record *r) { return r->count * 11 + 5; }
__attribute__((noinline)) long record_limit(struct record *r) { return r->limit * 13 + 6; }

static struct record one;

void _start(void) {
    long sum = record_id(&one) + record_size(&one) + record_flags(&one) + record_owner(&one)
             + record_count(&one) + record_limit(&one);
    __asm__ volatile("mov %0, %%rdi; mov $60, %%eax; syscall" : : "r"(sum) : "rdi", "rax");
    for (;;) {
    }
}
