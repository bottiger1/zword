# A function described by several rows of the exception directory, as
# MSVC writes for a function whose cold blocks are placed apart. The unwind
# data is written by hand (no .seh directives) so that each later row ends
# where the next code starts and chains to the first row, as in MSVC output.
#
#   parse_name (row 1)        prologue saves rbx, rsi and allocates 40 bytes,
#                             then jumps with the frame allocated to
#   parse_name_more (row 4)   the main path, or to
#   parse_name_cold (row 5)   the error path; both chain to row 1.
#   check (row 3)             jumps with nothing allocated to
#   check_slow (row 6)        which chains to row 3 and adds its own saves.
#
# The jump to check_slow leaves with the stack pointer as at entry, so the
# graph of check treats it as a tail call and never reaches check_slow.
	.intel_syntax noprefix
	.text
	.globl	main
	.p2align 4
main:
	sub	rsp, 40
	lea	rcx, [rip + name]
	lea	rdx, [rip + dog]
	call	parse_name
	mov	ecx, eax
	call	check
	add	rsp, 40
	ret
main_end:

	.p2align 4
parse_name:
	push	rbx
	push	rsi
	sub	rsp, 40
	mov	rbx, rcx
	mov	rsi, rdx
	test	rcx, rcx
	je	parse_name_cold
	jmp	parse_name_more
parse_name_end:

	.p2align 4
check:
	test	ecx, ecx
	je	.Lzero
	jmp	check_slow
.Lzero:
	xor	eax, eax
	ret
check_end:

	.p2align 4
report:
	lea	eax, [rcx + 1]
	ret

parse_name_more:
	mov	eax, dword ptr [rbx]
	mov	dword ptr [rsi], eax
	mov	eax, 1
	add	rsp, 40
	pop	rsi
	pop	rbx
	ret
parse_name_more_end:

parse_name_cold:
	mov	ecx, 7
	call	report
	xor	eax, eax
	add	rsp, 40
	pop	rsi
	pop	rbx
	ret
parse_name_cold_end:

check_slow:
	push	rbx
	sub	rsp, 32
	mov	ebx, ecx
	call	report
	add	eax, ebx
	add	rsp, 32
	pop	rbx
	ret
check_slow_end:

	.section .xdata,"dr"
	.p2align 2
main_unwind:
	.byte	0x01, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.p2align 2
parse_name_unwind:
	.byte	0x01, 0x06, 0x03, 0x00
	.byte	0x06, 0x42, 0x02, 0x60, 0x01, 0x30, 0x00, 0x00
	.p2align 2
check_unwind:
	.byte	0x01, 0x00, 0x00, 0x00
	.p2align 2
parse_name_more_unwind:
	.byte	0x21, 0x00, 0x00, 0x00
	.rva	parse_name
	.rva	parse_name_end
	.rva	parse_name_unwind
	.p2align 2
parse_name_cold_unwind:
	.byte	0x21, 0x00, 0x00, 0x00
	.rva	parse_name
	.rva	parse_name_end
	.rva	parse_name_unwind
	.p2align 2
check_slow_unwind:
	.byte	0x21, 0x05, 0x02, 0x00
	.byte	0x05, 0x32, 0x01, 0x30
	.rva	check
	.rva	check_end
	.rva	check_unwind

	.section .pdata,"dr"
	.p2align 2
	.rva	main, main_end, main_unwind
	.rva	parse_name, parse_name_end, parse_name_unwind
	.rva	check, check_end, check_unwind
	.rva	parse_name_more, parse_name_more_end, parse_name_more_unwind
	.rva	parse_name_cold, parse_name_cold_end, parse_name_cold_unwind
	.rva	check_slow, check_slow_end, check_slow_unwind

	.data
name:	.asciz "rex"
dog:	.long 0
