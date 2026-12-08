[org 0]
[bits 16]

; KosmOS FileBoot loader. This binary is persisted as
; /SYSTEM/64/ich.bin and is executed by stage2 from KosmFS.
; It validates /SYSTEM/64/hoch.elf, installs an INT 13h redirect for the
; bootloader_api kernel reads, then chainloads the established bootloader_api
; boot sector. BootInfo/paging/framebuffer behavior therefore stays unchanged,
; while the kernel bytes are sourced from KosmFS.

%ifndef ORIGINAL_BOOT_LBA
%define ORIGINAL_BOOT_LBA 2
%endif
%ifndef FAT_KERNEL_LBA
%define FAT_KERNEL_LBA 0
%endif
%ifndef KERNEL_SECTORS
%define KERNEL_SECTORS 0
%endif
%ifndef KERNEL_LEN
%define KERNEL_LEN 0
%endif
%ifndef KERNEL_SUM
%define KERNEL_SUM 0
%endif
%ifndef FILEBOOT_TAG
%define FILEBOOT_TAG 0x09020005
%endif

STORAGE_LBA_BASE equ 550912
HEADER_SECTORS equ 40
HEADER_SEG equ 0x2000
SCRATCH_SEG equ 0x3000
RESIDENT_SEG equ 0x9000

start:
    cli
    cld
    mov ax, cs
    mov ds, ax
    mov ss, ax
    mov sp, 0xFF00
    sti
    mov [boot_drive], dl
    xor ax,ax
    mov es,ax
    cmp dword [es:0x7c00+428],0x314f4246
    je .file_only
    cmp dword [es:0x7c00+428],0x31504246
    jne .disk_mode_done
.file_only:
    mov byte [file_only],1
.disk_mode_done:

    call print_booting

    mov byte [failure_code], '1'
    ; Load KosmFS metadata and locate the real kernel ELF.
    mov word [dap+2], HEADER_SECTORS
    mov word [dap+4], 0
    mov word [dap+6], HEADER_SEG
    mov dword [dap+8], STORAGE_LBA_BASE
    mov dword [dap+12], 0
    call bios_read
    jc fallback
    mov ax, HEADER_SEG
    mov es, ax
    cmp dword [es:0], 0x4d534f4b
    jne fallback
    cmp dword [es:4], 0x39565346
    jne fallback

    mov byte [failure_code], '2'
    mov si, kernel_path
    call find_file
    jc fallback
    cmp dword [found_len], KERNEL_LEN
    jne fallback
    mov eax, [found_start]
    add eax, STORAGE_LBA_BASE
    mov [sys_kernel_lba], eax

    mov byte [failure_code], '3'
    ; Validate the ELF header before redirecting any bootloader reads.
    mov word [dap+2], 1
    mov word [dap+4], 0
    mov word [dap+6], SCRATCH_SEG
    mov dword [dap+8], eax
    mov dword [dap+12], 0
    call bios_read
    jc fallback
    mov ax, SCRATCH_SEG
    mov es, ax
    cmp dword [es:0], 0x464c457f       ; 0x7F 'E' 'L' 'F'
    jne fallback
    cmp byte [es:4], 2                 ; ELFCLASS64
    jne fallback
    cmp byte [es:5], 1                 ; little endian
    jne fallback

    mov byte [failure_code], '4'
    ; Save original INT 13h vector.
    push ds
    xor ax, ax
    mov ds, ax
    mov ax, [0x004C]
    mov [cs:old13_off], ax
    mov ax, [0x004E]
    mov [cs:old13_seg], ax
    ; Reserve the upper 64 KiB of conventional RAM for the resident hook.
    cmp word [0x0413], 600
    jae .mem_ok
    pop ds
    jmp fallback
.mem_ok:
    mov word [0x0413], 576
    pop ds

    ; Copy this loader (including hook state) to reserved resident memory.
    push ds
    mov ax, cs
    mov ds, ax
    mov ax, RESIDENT_SEG
    mov es, ax
    xor si, si
    xor di, di
    mov cx, loader_end
    rep movsb
    pop ds

    ; Install resident INT 13h hook.
    push ds
    xor ax, ax
    mov ds, ax
    mov word [0x004C], int13_hook
    mov word [0x004E], RESIDENT_SEG
    pop ds

    ; Chainload the original bootloader_api boot sector using the *old* handler.
    mov word [dap_original+2], 1
    mov word [dap_original+4], 0x7C00
    mov word [dap_original+6], 0
    mov dword [dap_original+8], ORIGINAL_BOOT_LBA
    mov dword [dap_original+12], 0
    mov si, dap_original
    mov dl, [boot_drive]
    mov ah, 0x42
    pushf
    call far [old13_ptr]
    jc fallback_unhook
    mov dl, [boot_drive]
    jmp 0x0000:0x7C00

fallback_unhook:
    call remove_hook
fallback:
    call print_fallback
    jmp fallback_boot

remove_hook:
    push ds
    xor ax, ax
    mov ds, ax
    mov ax, [cs:old13_off]
    test ax, ax
    jz .done
    mov [0x004C], ax
    mov ax, [cs:old13_seg]
    mov [0x004E], ax
.done:
    pop ds
    ret

fallback_boot:
    cmp byte [file_only],1
    je file_only_recovery
    mov word [dap_original+2], 1
    mov word [dap_original+4], 0x7C00
    mov word [dap_original+6], 0
    mov dword [dap_original+8], ORIGINAL_BOOT_LBA
    mov dword [dap_original+12], 0
    mov si, dap_original
    mov dl, [boot_drive]
    mov ah, 0x42
    int 0x13
    jc fatal
    mov dl, [boot_drive]
    jmp 0x0000:0x7C00

; ---------------------------------------------------------------------------
; Resident INT 13h hook. For EDD reads of the bootloader FAT kernel sectors,
; IMPORTANT: after restoring our pushed registers SP points at the interrupt
; frame IP,CS,FLAGS, so FLAGS is [SS:SP+4]. After the temporary push bp below, FLAGS is
; [SS:BP+6]; touching +4 would corrupt the saved CS and freeze after SECOND STAGE.
; source the corresponding sector from /SYSTEM/64/hoch.elf instead.
; ---------------------------------------------------------------------------
int13_hook:
    cmp ah, 0x42
    jne .chain
    cmp dl, [cs:boot_drive]
    jne .chain

    ; bootloader_api stage 2 performs many ordinary FAT reads before it ever
    ; touches kernel-x86_64 (root directory, FAT, boot-stage-3, boot-stage-4).
    ; Do not rebuild those requests at all. Pass them byte-for-byte to the
    ; original BIOS handler. This keeps the proven stage-3/stage-4 path intact.
    cmp dword [si+12], 0
    jne .chain
    cmp word [si+2], 0
    je .chain
    push eax
    push ebx
    push ecx
    mov eax, [si+8]                    ; request start LBA
    mov ebx, eax
    xor ecx, ecx
    mov cx, [si+2]
    add ebx, ecx                       ; request end LBA (exclusive)
    cmp ebx, FAT_KERNEL_LBA
    jbe .no_overlap
    cmp eax, FAT_KERNEL_LBA + KERNEL_SECTORS
    jae .no_overlap
    pop ecx
    pop ebx
    pop eax
    jmp .intercept
.no_overlap:
    pop ecx
    pop ebx
    pop eax
    jmp .chain

.intercept:
    ; We use 32-bit arithmetic below, so preserve complete 32-bit GPR values.
    ; bootloader_api stage 2 is Rust code16 and legitimately uses EAX/EBX/etc.
    pushad
    push ds
    push es

    ; Capture the caller DAP while DS:SI still refers to it.
    mov ax, [si+2]
    mov [cs:req_count], ax
    mov ax, [si+4]
    mov [cs:req_off], ax
    mov ax, [si+6]
    mov [cs:req_seg], ax
    mov eax, [si+8]
    mov [cs:req_lba], eax

    ; Physical destination address = seg*16 + off.
    xor eax, eax
    mov ax, [cs:req_seg]
    shl eax, 4
    xor ebx, ebx
    mov bx, [cs:req_off]
    add eax, ebx
    mov [cs:buf_linear], eax
    mov word [cs:req_index], 0

.loop:
    movzx eax, word [cs:req_index]
    movzx ecx, word [cs:req_count]
    cmp eax, ecx
    jae .success
    sub ecx, eax                       ; sectors remaining in caller request

    mov edx, [cs:req_lba]
    add edx, eax                       ; current original source LBA
    mov [cs:chunk_count], cx           ; default: all remaining sectors
    mov byte [cs:redirected], 0

    ; Once a redirected read fails, finish the whole request from the original
    ; FAT source. Otherwise split only at the kernel boundaries.
    cmp byte [cs:fallback_triggered], 0
    jne .source_ready
    cmp edx, FAT_KERNEL_LBA
    jb .prefix_before_kernel
    cmp edx, FAT_KERNEL_LBA + KERNEL_SECTORS
    jae .source_ready

    ; Current position is inside kernel-x86_64: redirect this contiguous chunk
    ; to the same byte offset in /SYSTEM/64/hoch.elf.
    mov eax, FAT_KERNEL_LBA + KERNEL_SECTORS
    sub eax, edx
    cmp ecx, eax
    jbe .kernel_chunk_ready
    mov ecx, eax
.kernel_chunk_ready:
    mov [cs:chunk_count], cx
    mov eax, edx
    sub eax, FAT_KERNEL_LBA
    add eax, [cs:sys_kernel_lba]
    mov edx, eax
    mov byte [cs:redirected], 1
    jmp .source_ready

.prefix_before_kernel:
    ; A single bootloader_api buffer read can straddle the start of the kernel.
    ; Keep the prefix on the original FAT disk, then loop once more for kernel.
    mov eax, FAT_KERNEL_LBA
    sub eax, edx
    cmp ecx, eax
    jbe .prefix_count_ready
    mov ecx, eax
.prefix_count_ready:
    mov [cs:chunk_count], cx

.source_ready:
    ; Build one DAP for the whole contiguous chunk (normally up to 32 sectors),
    ; preserving bootloader_api's efficient BIOS access pattern.
    mov byte [cs:tmp_dap], 0x10
    mov byte [cs:tmp_dap+1], 0
    mov ax, [cs:chunk_count]
    mov [cs:tmp_dap+2], ax
    mov eax, [cs:buf_linear]
    mov ebx, eax
    and bx, 0x000F
    mov [cs:tmp_dap+4], bx
    shr eax, 4
    mov [cs:tmp_dap+6], ax
    mov [cs:tmp_dap+8], edx
    mov dword [cs:tmp_dap+12], 0

    push ds
    push cs
    pop ds
    mov si, tmp_dap
    mov dl, [cs:boot_drive]
    mov ah, 0x42
    pushf
    call far [cs:old13_ptr]
    pop ds
    jnc .chunk_ok
    cmp byte [cs:redirected], 1
    jne .error

    ; Never combine bytes of a new KosmFS kernel with the old FAT kernel.
    ; Abandon this entire boot attempt and restart the original loader.
    jmp resident_restart_fallback

.chunk_ok:
    ; Record coverage of the contiguous kernel prefix, not just a boot attempt.
    cmp byte [cs:redirected], 1
    jne .advance
    movzx eax, word [cs:req_index]
    add eax, [cs:req_lba]
    sub eax, FAT_KERNEL_LBA
    cmp eax, [cs:kernel_covered]
    ja .advance
    movzx ebx, word [cs:chunk_count]
    add eax, ebx
    cmp eax, [cs:kernel_covered]
    jbe .advance
    mov [cs:kernel_covered], eax
    cmp eax, KERNEL_SECTORS
    jb .advance
    cmp byte [cs:kernel_reported], 0
    jne .advance
    mov byte [cs:kernel_reported], 1
    pushad
    push ds
    push es
    push cs
    pop ds
    mov si, kernel_source_msg
    call print
    pop es
    pop ds
    popad
.advance:
    movzx eax, word [cs:chunk_count]
    mov ebx, eax
    shl eax, 9
    add [cs:buf_linear], eax
    add [cs:req_index], bx
    jmp .loop

.chain:
    jmp far [cs:old13_ptr]

.success:
    pop es
    pop ds
    popad
    xor ah, ah
    push bp
    mov bp, sp
    and word [ss:bp+6], 0xFFFE
    pop bp
    iret

.error:
    pop es
    pop ds
    popad
    mov ah, 1
    push bp
    mov bp, sp
    or word [ss:bp+6], 1
    pop bp
    iret

; The interrupted caller's stack and partially loaded ELF are abandoned.
resident_restart_fallback:
    cli
    mov ax, cs
    mov ds, ax
    mov ss, ax
    mov sp, 0x6000
    xor ax, ax
    mov es, ax
    mov ax, [old13_off]
    mov [es:0x004C], ax
    mov ax, [old13_seg]
    mov [es:0x004E], ax
    sti
    mov byte [failure_code], '5'
    call print_fallback
    jmp fallback_boot

; DS:SI = NUL path, ES = HEADER_SEG.
find_file:
    push ax
    push bx
    push cx
    push dx
    push si
    push di
    cmp word [es:8], 640
    ja .not_found
    ; entry_count counts occupied slots, NOT the last occupied index.
    ; Rename/delete leave holes: scan first 128 fixed-size entries; boot files are reserved in first 16.
    mov cx, 128
    mov di, 16
.next:
    test cx, cx
    jz .not_found
    mov bx, di
    add bx, 128
    cmp byte [es:bx], 2
    jne .advance
    push cx
    push di
    push si
    mov bx, di
.compare:
    lodsb
    cmp al, [es:bx]
    jne .nomatch
    inc bx
    test al, al
    jnz .compare
    pop si
    pop di
    pop cx
    mov bx, di
    add bx, 129
    mov eax, [es:bx]
    mov [found_start], eax
    add bx, 4
    mov eax, [es:bx]
    mov [found_len], eax
    test eax, eax
    jz .not_found
    cmp eax, 838860800
    ja .not_found
    add eax, 511
    shr eax, 9
    mov edx, [found_start]
    cmp edx, 172
    jb .not_found
    add eax, edx
    jc .not_found
    cmp eax, 1638400
    ja .not_found
    clc
    jmp .done
.nomatch:
    pop si
    pop di
    pop cx
.advance:
    add di, 137
    dec cx
    jmp .next
.not_found:
    stc
.done:
    pop di
    pop si
    pop dx
    pop cx
    pop bx
    pop ax
    ret

bios_read:
    mov si, dap
    mov dl, [boot_drive]
    mov ah, 0x42
    int 0x13
    ret

print_booting:
    mov si, booting_msg
    call print
    mov si, executing_msg
    call print
    ret
print_fallback:
    mov si, fallback_msg
    call print
    mov si, fallback_detail
    call print
    ret
print:
    lodsb
    test al, al
    jz .done
    mov ah, 0x0E
    mov bh, 0
    mov bl, 0x0F
    int 0x10
    jmp print
.done:
    ret
resident_fallback_message:
    cmp byte [cs:fallback_printed], 0
    jne .done
    mov byte [cs:fallback_printed], 1
    push ax
    push bx
    push si
    push ds
    push cs
    pop ds
    mov si, fallback_msg
.rf_loop:
    lodsb
    test al, al
    jz .rf_done
    mov ah, 0x0E
    mov bh, 0
    mov bl, 0x0C
    int 0x10
    jmp .rf_loop
.rf_done:
    pop ds
    pop si
    pop bx
    pop ax
.done:
    ret

file_only_recovery:
    mov si,file_only_msg
    call print
    xor ah,ah
    int 0x16
    int 0x19
    jmp $

fatal:
    mov si, fatal_msg
    call print
    xor ah, ah
    int 0x16
    int 0x19
    jmp $

boot_drive db 0
file_only db 0
found_start dd 0
found_len dd 0
sys_kernel_lba dd 0

old13_ptr:
old13_off dw 0
old13_seg dw 0

req_count dw 0
req_index dw 0
chunk_count dw 0
req_off dw 0
req_seg dw 0
req_lba dd 0
buf_linear dd 0
redirected db 0
kernel_covered dd 0
kernel_reported db 0
fallback_triggered db 0
fallback_printed db 0

tmp_dap times 16 db 0

dap:
    db 0x10, 0
    dw 1
    dw 0
    dw 0
    dq 0

dap_original:
    db 0x10, 0
    dw 1
    dw 0x7C00
    dw 0
    dq ORIGINAL_BOOT_LBA

kernel_path db "/SYSTEM/64/hoch.elf", 0
booting_msg db 13,10,"BOOTING OVER /SYSTEM/64/ich.bin",13,10,0
executing_msg db "ACTIVE ich.bin: 9.2.5",13,10,0
fallback_msg db 13,10,"FALLBACK AUSGELOEST",13,10,0
fallback_detail db "FB-K"
failure_code db "0",13,10,0
kernel_source_msg db 13,10,"KERNEL READ: /SYSTEM/64/hoch.elf",13,10,0
file_only_msg db 13,10,"FileBoot recovery: boot from KosmOS USB and reinstall.",13,10,0
fatal_msg db 13,10,"KosmOS boot media read error.",13,10,0
loader_version_tag dd FILEBOOT_TAG   ; embedded release tag; changes ich.bin hash each release

loader_end:
