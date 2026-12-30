// The order of plain loads beside an instruction other threads see.
struct job {
    int first;
    int state;
    int count;
    int last;
};

// The state is read before the member it guards, and the count is locked.
int asked(struct job *j) {
    __atomic_fetch_add(&j->count, 1, __ATOMIC_SEQ_CST);
    int state = __atomic_load_n(&j->state, __ATOMIC_ACQUIRE);
    int value = j->first;
    if (state == 2)
        return value * 7 + j->last;
    return value - 3;
}

// The same without a locked instruction.
int plain(struct job *j) {
    int state = __atomic_load_n(&j->state, __ATOMIC_ACQUIRE);
    int value = j->first;
    if (state == 2)
        return value * 7 + j->last;
    return value - 3;
}

// Waits for another thread, then reads.
int waited(struct job *j) {
    while (__atomic_load_n(&j->count, __ATOMIC_ACQUIRE) == 0)
        ;
    int state = __atomic_load_n(&j->state, __ATOMIC_ACQUIRE);
    int value = j->first;
    if (state == 2)
        return value * 7 + j->last;
    return value - 3;
}

// One load alone beside a locked instruction.
int counted(struct job *j) {
    __atomic_fetch_add(&j->count, 1, __ATOMIC_SEQ_CST);
    return j->first;
}

// The same reads through pointers, an index and floating point.
#define NOW(p) (*(volatile __typeof__(*(p)) *)(p))

int pointers(int *count, int *p, int *q) {
    __atomic_fetch_add(count, 1, __ATOMIC_SEQ_CST);
    int state = NOW(p);
    int value = NOW(q);
    if (state == 2)
        return value * 7;
    return value - 3;
}

int indexed(int *count, int *p, long i, long k) {
    __atomic_fetch_add(count, 1, __ATOMIC_SEQ_CST);
    int state = NOW(&p[i]);
    int value = NOW(&p[k]);
    if (state == 2)
        return value * 7;
    return value - 3;
}

double doubles(int *count, double *p, double *q) {
    __atomic_fetch_add(count, 1, __ATOMIC_SEQ_CST);
    double state = NOW(p);
    double value = NOW(q);
    if (state == 2)
        return value * 7;
    return value - 3;
}

float floats(int *count, float *p) {
    __atomic_fetch_add(count, 1, __ATOMIC_SEQ_CST);
    float state = NOW(&p[1]);
    float value = NOW(&p[0]);
    if (state > 2)
        return value * 7;
    return value - 3;
}

int waited_floats(float *p) {
    while (NOW(&p[2]) == 0)
        ;
    float state = NOW(&p[1]);
    float value = NOW(&p[0]);
    if (state > 2)
        return (int)(value * 7);
    return (int)(value - 3);
}

// No instruction for other threads, and one load beside a locked one.
int pointers_plain(int *p, int *q) {
    int state = NOW(p);
    int value = NOW(q);
    if (state == 2)
        return value * 7;
    return value - 3;
}

float floats_counted(int *count, float *p) {
    __atomic_fetch_add(count, 1, __ATOMIC_SEQ_CST);
    return NOW(&p[1]) * 3;
}
