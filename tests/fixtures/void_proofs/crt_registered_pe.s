# Hand-written Microsoft x64 code in the shapes of the C runtime that
# MSVC links statically: _initterm and _initterm_e as initterm.cpp
# compiles (here calling RAX directly), atexit, _onexit and the static
# UCRT's _crt_atexit, and the dynamic initializers and atexit destructors
# the compiler emits for C++ objects of static storage duration. The
# tables stand for the .CRT$XI and .CRT$XC sections. Built by build.sh;
# see README.md for what each function is.
	.intel_syntax noprefix
	.text

	.globl	dll_entry
	.p2align 4
dll_entry:
.seh_proc dll_entry
	sub	rsp, 40
	.seh_stackalloc 40
	.seh_endprologue
	lea	rdx, [rip + xi_z]
	lea	rcx, [rip + xi_a]
	call	initterm_e
	test	eax, eax
	jne	1f
	lea	rdx, [rip + xc_z]
	lea	rcx, [rip + xc_a]
	call	initterm
	lea	rdx, [rip + xd_z]
	lea	rcx, [rip + xd_a]
	call	initterm
	lea	rdx, [rip + fk_z]
	lea	rcx, [rip + fk_a]
	call	fake_initterm
	call	api_reinit
	call	api_peek
1:	mov	eax, 1
	add	rsp, 40
	ret
.seh_endproc

	.p2align 4
initterm:
.seh_proc initterm
	.seh_endprologue
	cmp	rcx, rdx
	je	3f
	mov	[rsp + 8], rbx
	push	rdi
	sub	rsp, 32
	mov	rdi, rdx
	mov	rbx, rcx
2:	mov	rax, [rbx]
	test	rax, rax
	je	4f
	call	rax
4:	add	rbx, 8
	cmp	rbx, rdi
	jne	2b
	mov	rbx, [rsp + 48]
	add	rsp, 32
	pop	rdi
3:	ret
.seh_endproc

	.p2align 4
initterm_e:
.seh_proc initterm_e
	.seh_endprologue
	mov	[rsp + 8], rbx
	push	rdi
	sub	rsp, 32
	mov	rdi, rdx
	mov	rbx, rcx
	cmp	rcx, rdx
	je	5f
2:	mov	rax, [rbx]
	test	rax, rax
	je	4f
	call	rax
	test	eax, eax
	jne	6f
4:	add	rbx, 8
	cmp	rbx, rdi
	jne	2b
5:	xor	eax, eax
6:	mov	rbx, [rsp + 48]
	add	rsp, 32
	pop	rdi
	ret
.seh_endproc

# Not _initterm: it keeps what each entry returns.
	.p2align 4
fake_initterm:
.seh_proc fake_initterm
	.seh_endprologue
	cmp	rcx, rdx
	je	3f
	mov	[rsp + 8], rbx
	push	rdi
	sub	rsp, 32
	mov	rdi, rdx
	mov	rbx, rcx
2:	mov	rax, [rbx]
	test	rax, rax
	je	4f
	call	rax
	mov	[rip + last_result], rax
4:	add	rbx, 8
	cmp	rbx, rdi
	jne	2b
	mov	rbx, [rsp + 48]
	add	rsp, 32
	pop	rdi
3:	ret
.seh_endproc

	.p2align 4
atexit_:
.seh_proc atexit_
	sub	rsp, 40
	.seh_stackalloc 40
	.seh_endprologue
	call	onexit_
	neg	rax
	.byte	0x1b, 0xc0		# sbb eax, eax as MSVC encodes it
	neg	eax
	dec	eax
	add	rsp, 40
	ret
.seh_endproc

	.p2align 4
onexit_:
.seh_proc onexit_
	push	rbx
	.seh_pushreg rbx
	sub	rsp, 32
	.seh_stackalloc 32
	.seh_endprologue
	cmp	qword ptr [rip + module_table], -1
	mov	rbx, rcx
	jne	1f
	call	crt_atexit_
	jmp	2f
1:	mov	rdx, rbx
	lea	rcx, [rip + module_table]
	call	register_onexit_
2:	xor	edx, edx
	test	eax, eax
	cmove	rdx, rbx
	mov	rax, rdx
	add	rsp, 32
	pop	rbx
	ret
.seh_endproc

	.p2align 4
crt_atexit_:
.seh_proc crt_atexit_
	.seh_endprologue
	mov	rdx, rcx
	lea	rcx, [rip + process_table]
	jmp	register_onexit_
.seh_endproc

	.p2align 4
register_onexit_:
.seh_proc register_onexit_
	.seh_endprologue
	mov	rax, [rcx]
	mov	[rax], rdx
	add	qword ptr [rcx], 8
	xor	eax, eax
	ret
.seh_endproc

	.p2align 4
read_flag:
.seh_proc read_flag
	.seh_endprologue
	mov	eax, [rip + flag]
	ret
.seh_endproc

# A C initializer: the result of read_flag.
	.p2align 4
c_init:
.seh_proc c_init
	sub	rsp, 40
	.seh_stackalloc 40
	.seh_endprologue
	call	read_flag
	add	rsp, 40
	ret
.seh_endproc

	.p2align 4
obj_ctor:
.seh_proc obj_ctor
	.seh_endprologue
	mov	qword ptr [rcx], 1
	mov	rax, rcx
	ret
.seh_endproc

	.p2align 4
obj_dtor:
.seh_proc obj_dtor
	.seh_endprologue
	mov	qword ptr [rcx], 0
	mov	rax, rcx
	ret
.seh_endproc

# Constructs obj and registers dtor_a.
	.p2align 4
dyn_init_a:
.seh_proc dyn_init_a
	sub	rsp, 40
	.seh_stackalloc 40
	.seh_endprologue
	lea	rcx, [rip + obj]
	call	obj_ctor
	lea	rcx, [rip + dtor_a]
	add	rsp, 40
	jmp	atexit_
.seh_endproc

	.p2align 4
dtor_a:
.seh_proc dtor_a
	.seh_endprologue
	lea	rcx, [rip + obj]
	jmp	obj_dtor
.seh_endproc

# Copies cfg: RAX holds the copied value at the return.
	.p2align 4
dyn_init_b:
.seh_proc dyn_init_b
	.seh_endprologue
	mov	rax, [rip + cfg]
	mov	[rip + cfg_copy], rax
	ret
.seh_endproc

# Registers dtor_b, but also stores its address.
	.p2align 4
dyn_init_c:
.seh_proc dyn_init_c
	.seh_endprologue
	lea	rcx, [rip + dtor_b]
	mov	[rip + saved_fn], rcx
	jmp	atexit_
.seh_endproc

	.p2align 4
dtor_b:
.seh_proc dtor_b
	.seh_endprologue
	mov	rax, [rip + cfg]
	mov	[rip + cfg_copy], rax
	ret
.seh_endproc

# In the initializer table, and called by api_reinit, which reads EAX.
	.p2align 4
dyn_init_shared:
.seh_proc dyn_init_shared
	.seh_endprologue
	mov	eax, [rip + flag]
	add	eax, 1
	mov	[rip + flag], eax
	ret
.seh_endproc

	.p2align 4
api_reinit:
.seh_proc api_reinit
	sub	rsp, 40
	.seh_stackalloc 40
	.seh_endprologue
	call	dyn_init_shared
	add	eax, 2
	add	rsp, 40
	ret
.seh_endproc

# In a table api_peek also reads an entry of, and calls.
	.p2align 4
peek_entry:
.seh_proc peek_entry
	.seh_endprologue
	mov	rax, [rip + cfg]
	mov	[rip + cfg_copy], rax
	ret
.seh_endproc

	.p2align 4
api_peek:
.seh_proc api_peek
	sub	rsp, 40
	.seh_stackalloc 40
	.seh_endprologue
	mov	rax, [rip + xd_a + 8]
	call	rax
	add	rax, 1
	add	rsp, 40
	ret
.seh_endproc

# In the table only fake_initterm is given.
	.p2align 4
fake_entry:
.seh_proc fake_entry
	.seh_endprologue
	mov	rax, [rip + cfg]
	mov	[rip + cfg_copy], rax
	ret
.seh_endproc

	.section .rdata,"dr"
	.p2align 3
xi_a:	.quad	0
	.quad	c_init
xi_z:	.quad	0
xc_a:	.quad	0
	.quad	dyn_init_a
	.quad	dyn_init_b
	.quad	dyn_init_c
	.quad	dyn_init_shared
	.quad	0
xc_z:	.quad	0
xd_a:	.quad	0
	.quad	peek_entry
xd_z:	.quad	0
fk_a:	.quad	fake_entry
fk_z:	.quad	0

	.data
	.p2align 3
module_table:	.quad	-1
process_table:	.quad	0
obj:	.quad	0
cfg:	.quad	5
cfg_copy:	.quad	0
saved_fn:	.quad	0
last_result:	.quad	0
flag:	.long	0
