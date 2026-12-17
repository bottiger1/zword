/* Differential test runner: runs each function of a test image natively and
 * runs zword's decompiled text of it (compiled from C), on the same inputs,
 * and reports where they disagree.
 *
 * Linked with tests.c (the generated table: one entry per function, with a
 * typed invoker that calls an address through the function's own prototype
 * and calling convention) and with the compiled text units (each defines
 * t1w_<n>, a wrapper with the same prototype that runs the text).
 *
 *     runner IMAGE [--native] [--only N]
 *
 * The image (an x86-64 ELF executable, ELF shared object or PE DLL linked at
 * a fixed base) is mapped at its own addresses, a shared object's dynamic
 * relocations bound to its own definitions, so the absolute addresses the text prints are
 * the image's. Pointer arguments point into four buffers at a fixed address,
 * refilled before every run; the image's writable memory is restored before
 * every run. A run's observable result is its return value at the
 * prototype's width and every byte of the buffers and of the image's
 * writable memory.
 *
 * Output, one line per item, tab-separated:
 *   N <test> <input> <ret-hex> <changes>   native outcome (with --native)
 *   D <test> <input> <status> <detail>     text outcome when not `ok`; an
 *                                          `unclaimed` line precedes the
 *                                          memory comparison of its run
 *   S <test> <ok> <mismatch> <crash> <stop> <timeout> <unclaimed> <native-fault>
 * <changes> lists changed byte runs against the initial state: `b<slot>+<hex
 * offset>=<hex bytes>` for buffers, `g<hex address>=<hex bytes>` for image
 * memory, `-` for none. */
#define _GNU_SOURCE
#include <elf.h>
#include <errno.h>
#include <fcntl.h>
#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <unistd.h>

#include "t1.h"

/* ----------------------------------------------------- shared with zword.h */
struct zr_regs zr_entry;
int zr_abi;
zr_u64 zr_call_return;
int zr_result_unclaimed;
int t1_unclaimed;
uint64_t t1_last_rax, t1_last_rdx;
int t1_pair_known;
unsigned __int128 t1_last_xmm0, t1_last_xmm1;

static sigjmp_buf t1_jump;
static volatile int t1_armed;
static const char *t1_stop_reason;

void zr_stop(const char *reason) {
    t1_stop_reason = reason;
    if (t1_armed) siglongjmp(t1_jump, 1000);
    fprintf(stderr, "zr_stop outside a run: %s\n", reason);
    _exit(3);
}

/* A Microsoft x64 call of `target` with the eight argument words `v`: each
 * of the first four in both its integer and its XMM register (the
 * convention passes a position in one of them, so the callee reads the
 * one its parameter takes), the rest on the stack above the home space.
 * What the callee leaves in RAX and XMM0 is kept as the last call's
 * results. */
zr_u64 t1_ms_icall(zr_u64 target, const zr_u64 *v);
__asm__(".text\n"
        ".globl t1_ms_icall\n"
        ".type t1_ms_icall, @function\n"
        "t1_ms_icall:\n"
        "    push %rbp\n"
        "    mov %rsp, %rbp\n"
        "    sub $0x50, %rsp\n"
        "    mov %rdi, %r11\n"
        "    mov 0x20(%rsi), %rax\n"
        "    mov %rax, 0x20(%rsp)\n"
        "    mov 0x28(%rsi), %rax\n"
        "    mov %rax, 0x28(%rsp)\n"
        "    mov 0x30(%rsi), %rax\n"
        "    mov %rax, 0x30(%rsp)\n"
        "    mov 0x38(%rsi), %rax\n"
        "    mov %rax, 0x38(%rsp)\n"
        "    mov 0x00(%rsi), %rcx\n"
        "    movq %rcx, %xmm0\n"
        "    mov 0x08(%rsi), %rdx\n"
        "    movq %rdx, %xmm1\n"
        "    mov 0x10(%rsi), %r8\n"
        "    movq %r8, %xmm2\n"
        "    mov 0x18(%rsi), %r9\n"
        "    movq %r9, %xmm3\n"
        "    call *%r11\n"
        "    mov %rax, t1_last_rax(%rip)\n"
        "    movdqu %xmm0, t1_last_xmm0(%rip)\n"
        "    leave\n"
        "    ret\n"
        ".size t1_ms_icall, .-t1_ms_icall\n");

/* A System V call of `target` with the eight integer argument words `v`
 * (the first six in RDI, RSI, RDX, RCX, R8 and R9, the rest on the stack)
 * and the eight floating-point words `f` in XMM0 to XMM7 (AL = 8, for a
 * variadic callee). What the callee leaves in RAX, RDX, XMM0 and XMM1 is
 * kept as the last call's results (a two-register result included, so
 * `t1_pair_known` is set). */
zr_u64 t1_sysv_icall(zr_u64 target, const zr_u64 *v, const zr_u64 *f);
__asm__(".text\n"
        ".globl t1_sysv_icall\n"
        ".type t1_sysv_icall, @function\n"
        "t1_sysv_icall:\n"
        "    push %rbp\n"
        "    mov %rsp, %rbp\n"
        "    sub $0x10, %rsp\n"
        "    mov %rdi, %r11\n"
        "    mov %rsi, %r10\n"
        "    mov 0x30(%r10), %rax\n"
        "    mov %rax, 0x00(%rsp)\n"
        "    mov 0x38(%r10), %rax\n"
        "    mov %rax, 0x08(%rsp)\n"
        "    movq 0x00(%rdx), %xmm0\n"
        "    movq 0x08(%rdx), %xmm1\n"
        "    movq 0x10(%rdx), %xmm2\n"
        "    movq 0x18(%rdx), %xmm3\n"
        "    movq 0x20(%rdx), %xmm4\n"
        "    movq 0x28(%rdx), %xmm5\n"
        "    movq 0x30(%rdx), %xmm6\n"
        "    movq 0x38(%rdx), %xmm7\n"
        "    mov 0x00(%r10), %rdi\n"
        "    mov 0x08(%r10), %rsi\n"
        "    mov 0x10(%r10), %rdx\n"
        "    mov 0x18(%r10), %rcx\n"
        "    mov 0x20(%r10), %r8\n"
        "    mov 0x28(%r10), %r9\n"
        "    mov $8, %eax\n"
        "    call *%r11\n"
        "    mov %rax, t1_last_rax(%rip)\n"
        "    mov %rdx, t1_last_rdx(%rip)\n"
        "    movdqu %xmm0, t1_last_xmm0(%rip)\n"
        "    movdqu %xmm1, t1_last_xmm1(%rip)\n"
        "    movl $1, t1_pair_known(%rip)\n"
        "    leave\n"
        "    ret\n"
        ".size t1_sysv_icall, .-t1_sysv_icall\n");

/* The native call of a function with a floating-point parameter in an XMM
 * register, made with the registers whole: `x` are the 128-bit argument
 * registers, a scalar's other lanes holding what the text is given there
 * (the conventions leave them as the caller's data), `g` the integer
 * argument registers and `s` sixteen stack words from the first stack
 * argument's slot. What the callee leaves in RAX, RDX, XMM0 and XMM1 is
 * kept. System V: RDI to R9, XMM0 to XMM7, AL = 8. */
void t1_sysv_call_lanes(zr_u64 target, const zr_u64 *g, const unsigned __int128 *x, const zr_u64 *s);
__asm__(".text\n"
        ".globl t1_sysv_call_lanes\n"
        ".type t1_sysv_call_lanes, @function\n"
        "t1_sysv_call_lanes:\n"
        "    push %rbp\n"
        "    mov %rsp, %rbp\n"
        "    push %rsi\n"
        "    push %rdi\n"
        "    sub $0x80, %rsp\n"
        "    mov %rdi, %r11\n"
        "    mov %rsi, %r10\n"
        "    movdqu 0x00(%rdx), %xmm0\n"
        "    movdqu 0x10(%rdx), %xmm1\n"
        "    movdqu 0x20(%rdx), %xmm2\n"
        "    movdqu 0x30(%rdx), %xmm3\n"
        "    movdqu 0x40(%rdx), %xmm4\n"
        "    movdqu 0x50(%rdx), %xmm5\n"
        "    movdqu 0x60(%rdx), %xmm6\n"
        "    movdqu 0x70(%rdx), %xmm7\n"
        "    mov %rcx, %rsi\n"
        "    mov %rsp, %rdi\n"
        "    mov $16, %ecx\n"
        "    cld\n"
        "    rep movsq\n"
        "    mov 0x00(%r10), %rdi\n"
        "    mov 0x08(%r10), %rsi\n"
        "    mov 0x10(%r10), %rdx\n"
        "    mov 0x18(%r10), %rcx\n"
        "    mov 0x20(%r10), %r8\n"
        "    mov 0x28(%r10), %r9\n"
        "    mov $8, %eax\n"
        "    call *%r11\n"
        "    mov %rax, t1_last_rax(%rip)\n"
        "    mov %rdx, t1_last_rdx(%rip)\n"
        "    movdqu %xmm0, t1_last_xmm0(%rip)\n"
        "    movdqu %xmm1, t1_last_xmm1(%rip)\n"
        "    add $0x80, %rsp\n"
        "    pop %rdi\n"
        "    pop %rsi\n"
        "    leave\n"
        "    ret\n"
        ".size t1_sysv_call_lanes, .-t1_sysv_call_lanes\n");

/* The same for Microsoft x64: RCX, RDX, R8 and R9, XMM0 to XMM3, the stack
 * words above the home space. */
void t1_ms_call_lanes(zr_u64 target, const zr_u64 *g, const unsigned __int128 *x, const zr_u64 *s);
__asm__(".text\n"
        ".globl t1_ms_call_lanes\n"
        ".type t1_ms_call_lanes, @function\n"
        "t1_ms_call_lanes:\n"
        "    push %rbp\n"
        "    mov %rsp, %rbp\n"
        "    push %rsi\n"
        "    push %rdi\n"
        "    sub $0xa0, %rsp\n"
        "    mov %rdi, %r11\n"
        "    mov %rsi, %r10\n"
        "    movdqu 0x00(%rdx), %xmm0\n"
        "    movdqu 0x10(%rdx), %xmm1\n"
        "    movdqu 0x20(%rdx), %xmm2\n"
        "    movdqu 0x30(%rdx), %xmm3\n"
        "    mov %rcx, %rsi\n"
        "    lea 0x20(%rsp), %rdi\n"
        "    mov $16, %ecx\n"
        "    cld\n"
        "    rep movsq\n"
        "    mov 0x00(%r10), %rcx\n"
        "    mov 0x08(%r10), %rdx\n"
        "    mov 0x10(%r10), %r8\n"
        "    mov 0x18(%r10), %r9\n"
        "    call *%r11\n"
        "    mov %rax, t1_last_rax(%rip)\n"
        "    movdqu %xmm0, t1_last_xmm0(%rip)\n"
        "    add $0xa0, %rsp\n"
        "    pop %rdi\n"
        "    pop %rsi\n"
        "    leave\n"
        "    ret\n"
        ".size t1_ms_call_lanes, .-t1_ms_call_lanes\n");

/* A System V call through a pointer with `ni` integer words `a` and `nf`
 * floating-point words `f` (both counted from index 1, as zr_icall's). */
zr_u64 t1_sysv_ficall(zr_u64 target, zr_u64 ni, const zr_u64 *a, zr_u64 nf, const zr_u64 *f) {
    zr_u64 v[8] = {0}, x[8] = {0};
    if (ni > 8) zr_stop("indirect call with more than 8 arguments");
    if (nf > 8) zr_stop("indirect call with more than 8 floating-point arguments");
    for (zr_u64 i = 0; i < ni; i++) v[i] = a[i + 1];
    for (zr_u64 i = 0; i < nf; i++) x[i] = f[i + 1];
    return t1_sysv_icall(target, v, x);
}

/* A call through a pointer the text makes (`(*e)(args)`): the image's
 * convention, integer arguments (under Microsoft x64 also in the XMM
 * register of each position, see `t1_ms_icall`; under System V the
 * floating-point ones the text marks go through `t1_sysv_ficall`). */
zr_u64 zr_icall(zr_u64 target, zr_u64 n, const zr_u64 *a) {
    zr_u64 v[8] = {0}, x[8] = {0};
    for (zr_u64 i = 0; i < n && i < 8; i++) v[i] = a[i + 1];
    if (n > 8) zr_stop("indirect call with more than 8 arguments");
    if (zr_abi == ZR_ABI_MS) return t1_ms_icall(target, v);
    return t1_sysv_icall(target, v, x);
}

zr_u64 zr_read_unknown(zr_u64 id) {
    (void)id;
    zr_stop("unknown value");
}

/* ------------------------------------------------------------------ image */
struct range {
    uint64_t start, size;
    unsigned char *snapshot;
};
static struct range writable[32];
static int nwritable;

static void fail(const char *what) {
    fprintf(stderr, "runner: %s (%s)\n", what, strerror(errno));
    exit(2);
}

static void map_fixed(uint64_t addr, uint64_t size) {
    uint64_t lo = addr & ~0xfffULL, hi = (addr + size + 0xfff) & ~0xfffULL;
    void *p = mmap((void *)lo, hi - lo, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE,
                   -1, 0);
    if (p == MAP_FAILED || (uint64_t)p != lo) fail("cannot map a fixed range");
}

static void add_writable(uint64_t start, uint64_t size) {
    if (nwritable == 32) fail("too many writable ranges");
    writable[nwritable].start = start;
    writable[nwritable].size = size;
    writable[nwritable].snapshot = malloc(size);
    memcpy(writable[nwritable].snapshot, (void *)start, size);
    nwritable++;
}

/* A shared object linked at a fixed base binds its calls through the PLT
 * and its GOT to its own definitions: apply its dynamic relocations as an
 * eager loader would (the load bias is 0). */
static void relocate_elf(const Elf64_Phdr *ph, int phnum) {
    const Elf64_Dyn *dyn = NULL;
    for (int i = 0; i < phnum; i++)
        if (ph[i].p_type == PT_DYNAMIC) dyn = (const Elf64_Dyn *)ph[i].p_vaddr;
    if (!dyn) return;
    uint64_t rela = 0, relasz = 0, jmprel = 0, pltrelsz = 0, symtab = 0;
    for (; dyn->d_tag != DT_NULL; dyn++) {
        switch (dyn->d_tag) {
        case DT_RELA: rela = dyn->d_un.d_ptr; break;
        case DT_RELASZ: relasz = dyn->d_un.d_val; break;
        case DT_JMPREL: jmprel = dyn->d_un.d_ptr; break;
        case DT_PLTRELSZ: pltrelsz = dyn->d_un.d_val; break;
        case DT_SYMTAB: symtab = dyn->d_un.d_ptr; break;
        }
    }
    const uint64_t tables[2][2] = {{rela, relasz}, {jmprel, pltrelsz}};
    for (int t = 0; t < 2; t++) {
        const Elf64_Rela *r = (const Elf64_Rela *)tables[t][0];
        for (uint64_t k = 0; r && k < tables[t][1] / sizeof *r; k++) {
            uint64_t *at = (uint64_t *)r[k].r_offset;
            uint32_t type = ELF64_R_TYPE(r[k].r_info);
            const Elf64_Sym *sym = (const Elf64_Sym *)symtab + ELF64_R_SYM(r[k].r_info);
            if (type == R_X86_64_NONE) continue;
            if (type == R_X86_64_RELATIVE) {
                *at = r[k].r_addend;
                continue;
            }
            if (type != R_X86_64_64 && type != R_X86_64_GLOB_DAT && type != R_X86_64_JUMP_SLOT)
                fail("unsupported dynamic relocation");
            if (!symtab || sym->st_shndx == SHN_UNDEF) fail("undefined symbol in a shared image");
            *at = sym->st_value + r[k].r_addend;
        }
    }
}

static void load_elf(const unsigned char *f, size_t n) {
    const Elf64_Ehdr *eh = (const Elf64_Ehdr *)f;
    if (eh->e_type != ET_EXEC && eh->e_type != ET_DYN) fail("the ELF image must be an executable or shared object");
    const Elf64_Phdr *ph = (const Elf64_Phdr *)(f + eh->e_phoff);
    for (int i = 0; i < eh->e_phnum; i++) {
        if (ph[i].p_type != PT_LOAD) continue;
        uint64_t lo = ph[i].p_vaddr & ~0xfffULL, hi = (ph[i].p_vaddr + ph[i].p_memsz + 0xfff) & ~0xfffULL;
        /* Segments may share a page: map each page once. A page already
         * mapped is one only where an earlier segment of the image holds
         * it; anything else there (the runner's own heap) is not the
         * image's to overwrite. */
        for (uint64_t pg = lo; pg < hi; pg += 0x1000) {
            void *p = mmap((void *)pg, 0x1000, PROT_READ | PROT_WRITE | PROT_EXEC,
                           MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE, -1, 0);
            if (p != MAP_FAILED && (uint64_t)p == pg) continue;
            if (p != MAP_FAILED || errno != EEXIST) fail("cannot map an ELF segment");
            int ours = 0;
            for (int j = 0; j < i && !ours; j++) {
                if (ph[j].p_type != PT_LOAD) continue;
                uint64_t jlo = ph[j].p_vaddr & ~0xfffULL, jhi = (ph[j].p_vaddr + ph[j].p_memsz + 0xfff) & ~0xfffULL;
                ours = jlo <= pg && pg < jhi;
            }
            if (!ours) fail("an ELF segment's page is already mapped by the runner");
        }
        if (ph[i].p_offset + ph[i].p_filesz > n) fail("truncated ELF segment");
        memcpy((void *)ph[i].p_vaddr, f + ph[i].p_offset, ph[i].p_filesz);
    }
    if (eh->e_type == ET_DYN) relocate_elf(ph, eh->e_phnum);
    for (int i = 0; i < eh->e_phnum; i++)
        if (ph[i].p_type == PT_LOAD && (ph[i].p_flags & PF_W)) add_writable(ph[i].p_vaddr, ph[i].p_memsz);
    for (int i = 0; i < eh->e_phnum; i++) {
        if (ph[i].p_type != PT_LOAD || (ph[i].p_flags & PF_W)) continue;
        uint64_t lo = ph[i].p_vaddr & ~0xfffULL, hi = (ph[i].p_vaddr + ph[i].p_memsz + 0xfff) & ~0xfffULL;
        int prot = PROT_READ | ((ph[i].p_flags & PF_X) ? PROT_EXEC : 0);
        /* Leave a page shared with a writable segment writable. */
        int shared = 0;
        for (int w = 0; w < nwritable; w++)
            if (writable[w].start < hi && writable[w].start + writable[w].size > lo) shared = 1;
        if (!shared) mprotect((void *)lo, hi - lo, prot);
    }
}

static void load_pe(const unsigned char *f, size_t n) {
    uint32_t pe = *(const uint32_t *)(f + 0x3c);
    if (pe + 0x108 > n || memcmp(f + pe, "PE\0\0", 4)) fail("not a PE image");
    uint16_t nsec = *(const uint16_t *)(f + pe + 6), opt = *(const uint16_t *)(f + pe + 20);
    const unsigned char *oh = f + pe + 24;
    if (*(const uint16_t *)oh != 0x20b) fail("not a PE32+ image");
    uint64_t base = *(const uint64_t *)(oh + 24);
    uint32_t image_size = *(const uint32_t *)(oh + 56), headers = *(const uint32_t *)(oh + 60);
    map_fixed(base, image_size);
    memcpy((void *)base, f, headers < n ? headers : n);
    const unsigned char *sh = oh + opt;
    for (int i = 0; i < nsec; i++, sh += 40) {
        uint32_t vsize = *(const uint32_t *)(sh + 8), va = *(const uint32_t *)(sh + 12);
        uint32_t rsize = *(const uint32_t *)(sh + 16), raw = *(const uint32_t *)(sh + 20);
        uint32_t ch = *(const uint32_t *)(sh + 36);
        uint32_t copy = rsize < vsize || vsize == 0 ? rsize : vsize;
        if (raw + copy > n) fail("truncated PE section");
        memcpy((void *)(base + va), f + raw, copy);
        if (ch & 0x80000000u) add_writable(base + va, vsize ? vsize : rsize);
    }
    sh = oh + opt;
    for (int i = 0; i < nsec; i++, sh += 40) {
        uint32_t vsize = *(const uint32_t *)(sh + 8), va = *(const uint32_t *)(sh + 12);
        uint32_t ch = *(const uint32_t *)(sh + 36);
        if (ch & 0x80000000u) continue;
        int prot = PROT_READ | ((ch & 0x20000000u) ? PROT_EXEC : 0);
        uint64_t lo = (base + va) & ~0xfffULL, hi = (base + va + vsize + 0xfff) & ~0xfffULL;
        mprotect((void *)lo, hi - lo, prot);
    }
}

/* Runs before the first allocation: the image's fixed pages are mapped
 * before the heap exists, so the heap (whose start the kernel randomizes
 * over a range that may hold them) cannot lie there. The file is read
 * through a mapping of its own, not the heap. */
static void load_image(const char *path) {
    int fd = open(path, O_RDONLY);
    if (fd < 0) fail("cannot open the image");
    struct stat st;
    if (fstat(fd, &st) || st.st_size <= 0) fail("cannot read the image");
    unsigned char *f = mmap(0, st.st_size, PROT_READ, MAP_PRIVATE, fd, 0);
    if (f == MAP_FAILED) fail("cannot read the image");
    close(fd);
    if (st.st_size > 4 && !memcmp(f, "\177ELF", 4)) zr_abi = ZR_ABI_SYSV, load_elf(f, st.st_size);
    else if (st.st_size > 2 && f[0] == 'M' && f[1] == 'Z') zr_abi = ZR_ABI_MS, load_pe(f, st.st_size);
    else fail("unknown image format");
    munmap(f, st.st_size);
}

/* ---------------------------------------------------------------- buffers */
static unsigned char initial[T1_BUF_COUNT][T1_BUF_SIZE];
static unsigned char native_buf[T1_BUF_COUNT][T1_BUF_SIZE];
static unsigned char *native_img[32];

static void reset(uint64_t kind, uint64_t seed) {
    for (int s = 0; s < T1_BUF_COUNT; s++) {
        t1_fill(initial[s], T1_BUF_SIZE, kind, seed, s);
        memcpy((void *)T1_BUF_ADDR(s), initial[s], T1_BUF_SIZE);
    }
    for (int w = 0; w < nwritable; w++) memcpy((void *)writable[w].start, writable[w].snapshot, writable[w].size);
    memset((void *)T1_STK_BASE, 0, T1_STK_SIZE);
}

static void hex(FILE *o, const unsigned char *p, size_t n) {
    for (size_t i = 0; i < n; i++) fprintf(o, "%02x", p[i]);
}

/* Changed byte runs of the current state against the initial one. */
static void changes(FILE *o) {
    int any = 0;
    for (int s = 0; s < T1_BUF_COUNT; s++) {
        const unsigned char *now = (const unsigned char *)T1_BUF_ADDR(s);
        for (size_t i = 0; i < T1_BUF_SIZE;) {
            if (now[i] == initial[s][i]) {
                i++;
                continue;
            }
            size_t j = i;
            while (j < T1_BUF_SIZE && now[j] != initial[s][j]) j++;
            fprintf(o, "%sb%d+%zx=", any ? "," : "", s, i);
            hex(o, now + i, j - i);
            any = 1;
            i = j;
        }
    }
    for (int w = 0; w < nwritable; w++) {
        const unsigned char *now = (const unsigned char *)writable[w].start;
        for (size_t i = 0; i < writable[w].size;) {
            if (now[i] == writable[w].snapshot[i]) {
                i++;
                continue;
            }
            size_t j = i;
            while (j < writable[w].size && now[j] != writable[w].snapshot[j]) j++;
            fprintf(o, "%sg%llx=", any ? "," : "", (unsigned long long)(writable[w].start + i));
            hex(o, now + i, j - i);
            any = 1;
            i = j;
        }
    }
    if (!any) fputc('-', o);
}

static void save_native(void) {
    for (int s = 0; s < T1_BUF_COUNT; s++) memcpy(native_buf[s], (void *)T1_BUF_ADDR(s), T1_BUF_SIZE);
    for (int w = 0; w < nwritable; w++) {
        if (!native_img[w]) native_img[w] = malloc(writable[w].size);
        memcpy(native_img[w], (void *)writable[w].start, writable[w].size);
    }
}

/* The first byte where the current state differs from the native run's, as
 * `where native=.. text=..` with a few bytes of context; 0 when none. */
static int memory_differs(char *out, size_t cap) {
    for (int s = 0; s < T1_BUF_COUNT; s++) {
        const unsigned char *now = (const unsigned char *)T1_BUF_ADDR(s);
        for (size_t i = 0; i < T1_BUF_SIZE; i++)
            if (now[i] != native_buf[s][i]) {
                size_t a = i & ~7UL;
                snprintf(out, cap, "b%d+%zx native=%016llx text=%016llx", s, a,
                         (unsigned long long)*(const uint64_t *)(native_buf[s] + a),
                         (unsigned long long)*(const uint64_t *)(now + a));
                return 1;
            }
    }
    for (int w = 0; w < nwritable; w++) {
        const unsigned char *now = (const unsigned char *)writable[w].start;
        for (size_t i = 0; i < writable[w].size; i++)
            if (now[i] != native_img[w][i]) {
                snprintf(out, cap, "g%llx native=%02x text=%02x", (unsigned long long)(writable[w].start + i),
                         native_img[w][i], now[i]);
                return 1;
            }
    }
    return 0;
}

/* ---------------------------------------------------------------- signals */
static void on_signal(int sig) {
    if (t1_armed) siglongjmp(t1_jump, sig);
    _exit(128 + sig);
}

/* CPU time, not wall time: a loaded host must not turn a slow run into a
 * timeout. */
static void arm_timer(int ms) {
    struct itimerval t = {{0, 0}, {ms / 1000, (ms % 1000) * 1000}};
    setitimer(ITIMER_PROF, &t, 0);
}

/* Runs one call; returns 0, a signal number, or 1000 for zr_stop. */
static int guarded(const t1_test *t, void *fn, const uint64_t *args, uint64_t *ret) {
    int r = sigsetjmp(t1_jump, 1);
    if (r == 0) {
        t1_armed = 1;
        arm_timer(2000);
        t->invoke(fn, args, ret);
    }
    t1_armed = 0;
    arm_timer(0);
    return r;
}

static int same_result(char kind, const uint64_t *r, const uint64_t *s) {
    uint64_t a = r[0], b = s[0];
    if (kind == 's') return a == b && r[1] == s[1];
    if (kind == 'f') {
        uint32_t x = (uint32_t)a, y = (uint32_t)b;
        /* NaN payloads are unspecified: any NaN is the same result. */
        if ((x & 0x7f800000u) == 0x7f800000u && (x & 0x7fffffu) && (y & 0x7f800000u) == 0x7f800000u &&
            (y & 0x7fffffu))
            return 1;
        return x == y;
    }
    if (kind == 'd') {
        uint64_t e = 0x7ff0000000000000ULL, m = 0xfffffffffffffULL;
        if ((a & e) == e && (a & m) && (b & e) == e && (b & m)) return 1;
    }
    return a == b;
}

static void run_test(int index, int native_dump) {
    const t1_test *t = &t1_tests[index];
    int ok = 0, mismatch = 0, crash = 0, stop = 0, timeout = 0, unclaimed = 0, native_fault = 0;
    /* The first bytes of the machine code: an empty body (`ret`) returns
     * whatever the caller left in the result registers. */
    const unsigned char *code = (const unsigned char *)(uintptr_t)t->native;
    printf("B\t%s\t", t->name);
    for (int i = 0; i < 8; i++) printf("%02x", code[i]);
    putchar('\n');
    for (int i = 0; i < t->ninputs; i++) {
        const uint64_t *in = t->inputs + (size_t)i * (t->nargs + 2);
        uint64_t kind = in[t->nargs], seed = in[t->nargs + 1];
        uint64_t nret[2] = {0, 0}, dret[2] = {0, 0};
        reset(kind, seed);
        int r = guarded(t, (void *)t->native, in, nret);
        if (r) {
            native_fault++;
            if (native_dump) printf("N\t%s\t%d\tfault-%d\t-\n", t->name, i, r);
            printf("D\t%s\t%d\tnative_fault\tsignal %d\n", t->name, i, r);
            continue;
        }
        if (native_dump) {
            printf("N\t%s\t%d\t%llx\t", t->name, i, (unsigned long long)nret[0]);
            changes(stdout);
            putchar('\n');
        }
        if (!t->text) continue;
        save_native();
        reset(kind, seed);
        t1_unclaimed = 0;
        zr_result_unclaimed = 0;
        r = guarded(t, t->text, in, dret);
        if (r == 1000) {
            stop++;
            printf("D\t%s\t%d\tstop\t%s\n", t->name, i, t1_stop_reason);
            continue;
        }
        if (r == SIGPROF) {
            timeout++;
            printf("D\t%s\t%d\ttimeout\t-\n", t->name, i);
            continue;
        }
        if (r) {
            crash++;
            printf("D\t%s\t%d\tcrash\tsignal %d native=%llx\n", t->name, i, r, (unsigned long long)nret[0]);
            continue;
        }
        char where[160];
        int claimed = !(t1_unclaimed || zr_result_unclaimed);
        if (!claimed) {
            unclaimed++;
            printf("D\t%s\t%d\tunclaimed\t-\n", t->name, i);
        }
        if (claimed && t->ret != 'v' && !same_result(t->ret, nret, dret)) {
            mismatch++;
            if (t->ret == 's')
                printf("D\t%s\t%d\treturn\tnative=%llx:%llx text=%llx:%llx\n", t->name, i,
                       (unsigned long long)nret[0], (unsigned long long)nret[1], (unsigned long long)dret[0],
                       (unsigned long long)dret[1]);
            else
                printf("D\t%s\t%d\treturn\tnative=%llx text=%llx\n", t->name, i, (unsigned long long)nret[0],
                       (unsigned long long)dret[0]);
        } else if (memory_differs(where, sizeof where)) {
            mismatch++;
            printf("D\t%s\t%d\tmemory\t%s\n", t->name, i, where);
        } else {
            ok++;
        }
    }
    printf("S\t%s\t%d\t%d\t%d\t%d\t%d\t%d\t%d\n", t->name, ok, mismatch, crash, stop, timeout, unclaimed,
           native_fault);
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: runner IMAGE [--native] [--only NAME]\n");
        return 2;
    }
    int native_dump = 0;
    const char *only = 0;
    for (int i = 2; i < argc; i++) {
        if (!strcmp(argv[i], "--native")) native_dump = 1;
        else if (!strcmp(argv[i], "--only") && i + 1 < argc) only = argv[++i];
    }
    load_image(argv[1]);
    for (int s = 0; s < T1_BUF_COUNT; s++) map_fixed(T1_BUF_ADDR(s), T1_BUF_SIZE);
    map_fixed(T1_STK_BASE, T1_STK_SIZE);
    static char altstack[1 << 16];
    stack_t ss = {.ss_sp = altstack, .ss_size = sizeof altstack, .ss_flags = 0};
    sigaltstack(&ss, 0);
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_signal;
    sa.sa_flags = SA_ONSTACK | SA_NODEFER;
    int sigs[] = {SIGSEGV, SIGBUS, SIGFPE, SIGILL, SIGTRAP, SIGPROF};
    for (unsigned i = 0; i < sizeof sigs / sizeof *sigs; i++) sigaction(sigs[i], &sa, 0);
    setvbuf(stdout, 0, _IOFBF, 1 << 16);
    for (int i = 0; i < t1_ntests; i++) {
        if (only && strcmp(only, t1_tests[i].name)) continue;
        /* A text can corrupt the process (a stray store into the runner's
         * own memory): each function runs in a child of its own. */
        fflush(stdout);
        pid_t pid = fork();
        if (pid == 0) {
            /* A bound on the whole function: SIGXCPU ends the child, which
             * is reported as an abort. */
            struct rlimit cpu = {120, 130};
            setrlimit(RLIMIT_CPU, &cpu);
            run_test(i, native_dump);
            fflush(stdout);
            _exit(0);
        }
        int status = 0;
        waitpid(pid, &status, 0);
        if (!WIFEXITED(status) || WEXITSTATUS(status)) {
            printf("D\t%s\t-\tabort\tstatus %d\n", t1_tests[i].name, status);
            printf("S\t%s\t0\t0\t1\t0\t0\t0\t0\n", t1_tests[i].name);
        }
    }
    fflush(stdout);
    return 0;
}
