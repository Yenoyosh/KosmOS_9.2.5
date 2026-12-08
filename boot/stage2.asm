[org 0x8000]
[bits 16]

; KosmOS v9.2.5 BIOS stage-2 preloader.
; First tries the real KosmFS FileBoot path:
;   /SYSTEM/64/ich.bin
; If the file is missing, stale, or unreadable, it prints exactly
; "FALLBACK AUSGELOEST" and chainloads the established bootloader_api path.

%ifndef ORIGINAL_BOOT_LBA
%define ORIGINAL_BOOT_LBA 2
%endif
%ifndef FILEBOOT_TAG
%define FILEBOOT_TAG 0x09020005
%endif
%define FILEBOOT_ABI 0x3142464B      ; "KFB1" - stable FileBoot ABI marker

STORAGE_LBA_BASE equ 550912
HEADER_SECTORS   equ 40
HEADER_SEG       equ 0x2000
SCRATCH_SEG      equ 0x3000
FILEBOOT_SEG     equ 0x1000

start:
    cli
    cld
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7000
    sti
    mov [boot_drive], dl

    mov ax, 0x0003
    int 0x10
    call clear_screen
    call hide_cursor
    call draw_clean_splash

    mov byte [failure_code], '1'
    call try_fileboot
    ; Success never returns: ich.bin takes over.
    call show_fallback
    jmp fallback_boot

try_fileboot:
    ; Read complete KosmFS v9 boot metadata prefix header.
    mov word [dap+2], HEADER_SECTORS
    mov word [dap+4], 0
    mov word [dap+6], HEADER_SEG
    mov dword [dap+8], STORAGE_LBA_BASE
    mov dword [dap+12], 0
    call bios_read
    jnc .header_read
    mov byte [failure_code], '4' ; FB-S4: BIOS read failed / no KosmFS on installer media
    jmp .fail
.header_read:
    mov ax, HEADER_SEG
    mov es, ax
    cmp dword [es:0], 0x4d534f4b       ; "KOSM"
    jne .fail
    cmp dword [es:4], 0x39565346       ; "FSV9"
    jne .fail

    ; yo.shi v3 = ABI(u32), version(u32), mode(u32).
    ; mode 0 binds SYSTEM/64 to this image tag; mode 1 is a verified component
    ; FileUpdate and may be newer than this stage2 while the ABI stays stable.
    mov byte [failure_code], '2'
    mov si, version_path
    call find_file
    jc .fail
    cmp dword [found_len], 12
    jne .fail
    mov eax, [found_start]
    add eax, STORAGE_LBA_BASE
    mov word [dap+2], 1
    mov word [dap+4], 0
    mov word [dap+6], SCRATCH_SEG
    mov dword [dap+8], eax
    mov dword [dap+12], 0
    call bios_read
    jc .fail
    mov ax, SCRATCH_SEG
    mov es, ax
    cmp dword [es:0], FILEBOOT_ABI
    jne .fail
    mov eax, [es:4]
    cmp eax, FILEBOOT_TAG
    je .marker_ok
    cmp dword [es:8], 1              ; verified component FileUpdate
    jne .fail
    cmp eax, FILEBOOT_TAG            ; only accept a newer component set
    jbe .fail
.marker_ok:
    mov [expected_tag], eax
    mov byte [failure_code], '3'

    ; Find and load the actual KosmFS ich.bin.
    mov ax, HEADER_SEG
    mov es, ax
    mov si, bootloader_path
    call find_file
    jc .fail
    mov eax, [found_len]
    cmp eax, 4
    jb .fail
    cmp eax, 65024
    ja .fail
    add eax, 511
    shr eax, 9
    cmp eax, 127
    ja .fail
    mov [boot_sectors], ax

    mov eax, [found_start]
    add eax, STORAGE_LBA_BASE
    mov dword [dap+8], eax
    mov word [dap+4], 0
    mov word [dap+6], FILEBOOT_SEG
    mov ax, [boot_sectors]
    mov [dap+2], ax
    mov dword [dap+12], 0
    call bios_read
    jc .fail

    ; The builder appends a four-byte release tag to ich.bin. Validate it
    ; against the committed yo.shi, including after component-only updates.
    mov ax, FILEBOOT_SEG
    mov es, ax
    mov bx, [found_len]
    sub bx, 4
    mov eax, [es:bx]
    cmp eax, [expected_tag]
    jne .fail

    ; Hand control to the file that really came from /SYSTEM/64.
    mov dl, [boot_drive]
    jmp FILEBOOT_SEG:0
.fail:
    stc
    ret

; DS:SI = NUL-terminated path, ES = HEADER_SEG.
; Returns found_start/found_len and CF clear for a file entry.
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
.next_entry:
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
    jmp .next_entry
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

fallback_boot:
    ; FBO1/FBP1 disks intentionally omit the raw kernel. Recover via USB.
    cmp dword [0x7c00+428],0x314f4246
    je file_only_recovery
    cmp dword [0x7c00+428],0x31504246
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
    jc disk_error
    mov dl, [boot_drive]
    jmp 0x0000:0x7C00

file_only_recovery:
    mov byte [text_attr],0x0C
    mov dh,20
    mov dl,12
    mov si,file_only_msg
    call print_at
    xor ah,ah
    int 0x16
    int 0x19
    jmp $

show_fallback:
    mov byte [text_attr], 0x0C
    mov dh, 17
    mov dl, 30
    mov si, fallback_msg
    call print_at
    mov dh, 18
    mov dl, 30
    mov si, fallback_detail
    call print_at
    ret

clear_screen:
    mov ax, 0x0600
    mov bh, 0x07
    mov cx, 0
    mov dx, 0x184F
    int 0x10
    mov ah, 0x02
    mov bh, 0
    xor dx, dx
    int 0x10
    ret

hide_cursor:
    mov ah, 0x01
    mov ch, 0x20
    mov cl, 0
    int 0x10
    ret

set_cursor:
    mov ah, 0x02
    mov bh, 0
    int 0x10
    ret

print_string:
.next:
    lodsb
    test al, al
    jz .done
    mov ah, 0x09
    mov bh, 0
    mov bl, [text_attr]
    mov cx, 1
    int 0x10
    mov ah, 0x03
    mov bh, 0
    int 0x10
    inc dl
    mov ah, 0x02
    mov bh, 0
    int 0x10
    jmp .next
.done:
    ret

print_at:
    call set_cursor
    call print_string
    ret

draw_clean_splash:
    mov byte [text_attr], 0x0F
    mov dh, 7
    mov dl, 37
    mov si, title
    call print_at
    mov byte [text_attr], 0x08
    mov dh, 9
    mov dl, 32
    mov si, version
    call print_at
    mov byte [text_attr], 0x0B
    mov dh, 12
    mov dl, 34
    mov si, starting
    call print_at
    ret

disk_error:
    mov ax, 0x0003
    int 0x10
    call clear_screen
    mov byte [text_attr], 0x0C
    mov dh, 11
    mov dl, 20
    mov si, disk_error_msg
    call print_at
    xor ah, ah
    int 0x16
    int 0x19
    jmp $

expected_tag dd 0
boot_drive db 0
text_attr db 0x07
boot_sectors dw 0
found_start dd 0
found_len dd 0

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

title db "KosmOS", 0
version db "Preloader 9.2.5", 0
starting db "Starting up...", 0
fallback_msg db "FALLBACK AUSGELOEST", 0
fallback_detail db "FB-S"
failure_code db "0", 0
file_only_msg db "FileBoot recovery: boot from KosmOS USB and reinstall.",0
disk_error_msg db "Boot media read error. Press any key to reboot.", 0
bootloader_path db "/SYSTEM/64/ich.bin", 0
version_path db "/SYSTEM/64/yo.shi", 0
