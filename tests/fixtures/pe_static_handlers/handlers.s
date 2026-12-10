# Language handlers that the image links in itself, as a C runtime linked
# statically leaves them: no import or export names them, and each stores
# through its arguments, so its code alone does not say what it is. The
# handler data of the functions that name them says it:
#
#   frame_handler   named by owner_a and owner_b, whose data are FH3 FuncInfo
#                   records (magic 0x19930522) with one cleanup state each.
#   scope_handler   named by guarded_a and guarded_b, whose data are C scope
#                   tables with one __except row each.
#   mixed_handler   named by mixed_a, whose data is an FH3 FuncInfo, and by
#                   mixed_b, whose data is a C scope table: the owners
#                   disagree, so it stays unidentified.
#
# The unwind data is written by hand. Each owner allocates 40 bytes in a
# 4-byte prologue and declares both handler flags.
	.intel_syntax noprefix
	.text
	.globl	main
	.p2align 4
main:
	sub	rsp, 40
	mov	ecx, 1
	call	owner_a
	call	owner_b
	call	guarded_a
	call	guarded_b
	call	mixed_a
	call	mixed_b
	add	rsp, 40
	ret
main_end:

	.p2align 4
frame_handler:
	mov	qword ptr [rcx + 8], rdx
	mov	eax, 1
	ret
frame_handler_end:

	.p2align 4
scope_handler:
	mov	qword ptr [rcx + 16], rdx
	mov	eax, 1
	ret
scope_handler_end:

	.p2align 4
mixed_handler:
	mov	qword ptr [rcx + 24], rdx
	mov	eax, 1
	ret
mixed_handler_end:

	.p2align 4
work:
	lea	eax, [rcx + 1]
	ret
work_end:

	.p2align 4
release:
	sub	rsp, 40
	mov	ecx, 2
	call	work
	add	rsp, 40
	ret
release_end:

	.p2align 4
owner_a:
	sub	rsp, 40
owner_a_call:
	call	work
	add	rsp, 40
	ret
owner_a_end:

	.p2align 4
owner_b:
	sub	rsp, 40
owner_b_call:
	call	work
	add	eax, 3
	add	rsp, 40
	ret
owner_b_end:

	.p2align 4
guarded_a:
	sub	rsp, 40
guarded_a_begin:
	call	work
guarded_a_end:
	add	rsp, 40
	ret
guarded_a_target:
	mov	eax, -1
	add	rsp, 40
	ret
guarded_a_fn_end:

	.p2align 4
guarded_b:
	sub	rsp, 40
guarded_b_begin:
	call	work
	add	eax, 5
guarded_b_end:
	add	rsp, 40
	ret
guarded_b_target:
	mov	eax, -2
	add	rsp, 40
	ret
guarded_b_fn_end:

	.p2align 4
mixed_a:
	sub	rsp, 40
mixed_a_call:
	call	work
	add	rsp, 40
	ret
mixed_a_end:

	.p2align 4
mixed_b:
	sub	rsp, 40
mixed_b_begin:
	call	work
mixed_b_end:
	add	rsp, 40
	ret
mixed_b_target:
	xor	eax, eax
	add	rsp, 40
	ret
mixed_b_fn_end:

	.section .xdata,"dr"
	.p2align 2
frame_unwind:
	.byte	0x01, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.p2align 2
leaf_unwind:
	.byte	0x01, 0x00, 0x00, 0x00
	.p2align 2
owner_a_unwind:
	.byte	0x19, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.rva	frame_handler
	.rva	info_a
	.p2align 2
owner_b_unwind:
	.byte	0x19, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.rva	frame_handler
	.rva	info_b
	.p2align 2
guarded_a_unwind:
	.byte	0x19, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.rva	scope_handler
	.long	1
	.rva	guarded_a_begin, guarded_a_end
	.long	1
	.rva	guarded_a_target
	.p2align 2
guarded_b_unwind:
	.byte	0x19, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.rva	scope_handler
	.long	1
	.rva	guarded_b_begin, guarded_b_end
	.long	1
	.rva	guarded_b_target
	.p2align 2
mixed_a_unwind:
	.byte	0x19, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.rva	mixed_handler
	.rva	info_mixed
	.p2align 2
mixed_b_unwind:
	.byte	0x19, 0x04, 0x01, 0x00
	.byte	0x04, 0x42, 0x00, 0x00
	.rva	mixed_handler
	.long	1
	.rva	mixed_b_begin, mixed_b_end
	.long	1
	.rva	mixed_b_target

	.section .pdata,"dr"
	.p2align 2
	.rva	main, main_end, frame_unwind
	.rva	frame_handler, frame_handler_end, leaf_unwind
	.rva	scope_handler, scope_handler_end, leaf_unwind
	.rva	mixed_handler, mixed_handler_end, leaf_unwind
	.rva	work, work_end, leaf_unwind
	.rva	release, release_end, frame_unwind
	.rva	owner_a, owner_a_end, owner_a_unwind
	.rva	owner_b, owner_b_end, owner_b_unwind
	.rva	guarded_a, guarded_a_fn_end, guarded_a_unwind
	.rva	guarded_b, guarded_b_fn_end, guarded_b_unwind
	.rva	mixed_a, mixed_a_end, mixed_a_unwind
	.rva	mixed_b, mixed_b_fn_end, mixed_b_unwind

# FH3 FuncInfo records: magic, maxState, unwind map, no try blocks, the
# instruction-to-state map, unwind help, no type list, EH flags. State 0
# runs release when an exception leaves the call.
	.section .rdata,"dr"
	.p2align 2
info_a:
	.long	0x19930522, 1
	.rva	unwind_map
	.long	0, 0, 3
	.rva	states_a
	.long	32, 0, 1
info_b:
	.long	0x19930522, 1
	.rva	unwind_map
	.long	0, 0, 3
	.rva	states_b
	.long	32, 0, 1
info_mixed:
	.long	0x19930522, 1
	.rva	unwind_map
	.long	0, 0, 3
	.rva	states_mixed
	.long	32, 0, 1
unwind_map:
	.long	-1
	.rva	release
states_a:
	.rva	owner_a
	.long	-1
	.rva	owner_a_call
	.long	0
	.rva	owner_a_call + 5
	.long	-1
states_b:
	.rva	owner_b
	.long	-1
	.rva	owner_b_call
	.long	0
	.rva	owner_b_call + 5
	.long	-1
states_mixed:
	.rva	mixed_a
	.long	-1
	.rva	mixed_a_call
	.long	0
	.rva	mixed_a_call + 5
	.long	-1
