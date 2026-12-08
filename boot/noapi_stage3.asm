[org 0x10000]
[bits 32]

; KosmOS v7 experimental BIOS no-bootloader-api stage3 payload.
; This is NOT the full BlueGUI kernel yet. It proves that the custom
; BIOS loader can leave real mode, enter protected mode, and execute
; code without bootloader-api.

start:
    cli
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax
    mov ss, ax
    mov esp, 0x90000

    ; Mode 13h framebuffer is physical 0xA0000. Stage2 left us in that mode.
    mov edi, 0x000A0000
    mov ecx, 32000
    mov ax, 0x0101
    rep stosw

    ; top success stripe
    mov edi, 0x000A0000 + 320*28 + 38
    mov ecx, 244
.top_line:
    mov byte [edi], 0x1F
    inc edi
    loop .top_line

    ; draw simple block letters: KOSMOS NOAPI OK
    call draw_blocks

.halt:
    hlt
    jmp .halt

; very small graphics proof, avoids BIOS calls in protected mode
rect:
    ; eax=x, ebx=y, ecx=w, edx=h, esi=color
    push eax
    push ebx
    push ecx
    push edx
    push edi
    push ebp
    mov ebp, edx
.yloop:
    mov edi, 0x000A0000
    mov edx, ebx
    imul edx, edx, 320
    add edi, edx
    add edi, eax
    push ecx
.xloop:
    mov al, [color_val]
    mov byte [edi], al
    inc edi
    loop .xloop
    pop ecx
    inc ebx
    dec ebp
    jnz .yloop
    pop ebp
    pop edi
    pop edx
    pop ecx
    pop ebx
    pop eax
    ret

color_val db 0

draw_blocks:
    ; A minimal readable success screen in graphics mode.
    ; KOSMOS
    mov byte [color_val], 0x1F
    mov eax, 54
    mov ebx, 64
    mov ecx, 212
    mov edx, 8
    call rect
    mov eax, 54
    mov ebx, 94
    mov ecx, 212
    mov edx, 8
    call rect

    ; NO API custom BIOS loader works
    mov byte [color_val], 0x0B
    mov eax, 70
    mov ebx, 124
    mov ecx, 180
    mov edx, 6
    call rect
    mov byte [color_val], 0x0F
    mov eax, 92
    mov ebx, 144
    mov ecx, 136
    mov edx, 6
    call rect
    ret
