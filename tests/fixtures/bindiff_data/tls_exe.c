/* An executable's entry, for the local-exec model. */
int t_tls(void);
int t_zero(void);
void _start(void) {
    int sum = t_tls() + t_zero();
    __asm__ volatile("mov %0, %%edi; mov $60, %%eax; syscall" : : "r"(sum) : "rdi", "rax");
    for (;;) {
    }
}
