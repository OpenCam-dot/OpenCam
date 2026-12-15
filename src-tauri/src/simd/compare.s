# 입력 두 개와 양쪽에서 읽을 바이트 수(32의 배수, 0 제외)
.text
.p2align 4
.globl oc_equal
oc_equal:
    # 화면이 바뀌었으면 첫 묶음에서 바로 끝낸다. 같으면 네 묶음씩 합쳐 검사한다.
    vmovdqu ymm0, [rcx]
    vpxor ymm0, ymm0, [rdx]
    vptest ymm0, ymm0
    jnz .Lnot_equal
    mov eax, 32
    mov r9, r8
    sub r9, 128
    jb .Lsame_tail
    cmp rax, r9
    ja .Lsame_tail
.Lsame_row:
    vmovdqu ymm0, [rcx + rax]
    vmovdqu ymm1, [rcx + rax + 32]
    vmovdqu ymm2, [rcx + rax + 64]
    vmovdqu ymm3, [rcx + rax + 96]
    vpxor ymm0, ymm0, [rdx + rax]
    vpxor ymm1, ymm1, [rdx + rax + 32]
    vpxor ymm2, ymm2, [rdx + rax + 64]
    vpxor ymm3, ymm3, [rdx + rax + 96]
    vpor ymm0, ymm0, ymm1
    vpor ymm2, ymm2, ymm3
    vpor ymm0, ymm0, ymm2
    vptest ymm0, ymm0
    jnz .Lnot_equal
    add rax, 128
    cmp rax, r9
    jbe .Lsame_row
.Lsame_tail:
    cmp rax, r8
    je .Lsame_end
    vmovdqu ymm0, [rcx + rax]
    vpxor ymm0, ymm0, [rdx + rax]
    vptest ymm0, ymm0
    jnz .Lnot_equal
    add rax, 32
    jmp .Lsame_tail
.Lsame_end:
    mov eax, 1
    vzeroupper
    ret
.Lnot_equal:
    xor eax, eax
    vzeroupper
    ret

# 영상 요약은 한 줄의 표본만 읽는다. 인덱스는 픽셀 단위다.
.p2align 5
.Lsample_order:
    .long 0, 1, 2, 3, 4, 5, 6, 7
.Lsample_threshold:
    .fill 32, 1, 20
.globl oc_sampled
oc_sampled:
    vmovd xmm0, r9d
    vpbroadcastd ymm0, xmm0
    vpmulld ymm0, ymm0, [rip + .Lsample_order]
    shl r9, 5
    vpxor ymm5, ymm5, ymm5
    xor eax, eax
.Lsample_next:
    vpcmpeqd ymm1, ymm1, ymm1
    vmovdqa ymm2, ymm1
    vpgatherdd ymm3, [rcx + ymm0 * 4], ymm1
    vpgatherdd ymm4, [rdx + ymm0 * 4], ymm2
    vpsubusb ymm1, ymm3, ymm4
    vpsubusb ymm2, ymm4, ymm3
    vpor ymm1, ymm1, ymm2
    vpsubusb ymm1, ymm1, [rip + .Lsample_threshold]
    vpcmpeqd ymm1, ymm1, ymm5
    vmovmskps r10d, ymm1
    xor r10d, 255
    popcnt r10d, r10d
    add rax, r10
    add rcx, r9
    add rdx, r9
    sub r8, 8
    jnz .Lsample_next
    vzeroupper
    ret

# R9D는 채널 기준, 다섯 번째 인자는 네 채널 합 기준, 여섯 번째 인자는 허용 픽셀 수
.p2align 4
.globl oc_changed
oc_changed:
    vmovd xmm0, r9d
    vpbroadcastb ymm0, xmm0
    vpbroadcastd ymm1, dword ptr [rsp + 40]
    mov r11, [rsp + 48]
    vpxor ymm5, ymm5, ymm5
    xor eax, eax
.Ldiff_loop:
    vmovdqu ymm2, [rcx]
    vmovdqu ymm3, [rdx]
    # 양 방향으로 0 아래를 잘라 빼고 합쳐서 절댓값을 만든다.
    vpsubusb ymm4, ymm2, ymm3
    vpsubusb ymm3, ymm3, ymm2
    vpor ymm4, ymm3, ymm4
    vpsubusb ymm3, ymm4, ymm0
    # 인접한 두 채널씩 더하고 두 쌍을 다시 더한다. 최대 1020이다.
    vpmaddubsw ymm4, ymm4, [rip + .Lbyte_ones]
    vpmaddwd ymm4, ymm4, [rip + .Lword_ones]
    vpcmpgtd ymm4, ymm4, ymm1
    vpor ymm3, ymm3, ymm4
    vpcmpeqd ymm3, ymm3, ymm5
    vmovmskps r10d, ymm3
    xor r10d, 255
    popcnt r10d, r10d
    add rax, r10
    cmp rax, r11
    ja .Ldiff_end
    add rcx, 32
    add rdx, 32
    sub r8, 32
    jnz .Ldiff_loop
.Ldiff_end:
    vzeroupper
    ret

.p2align 5
.Lbyte_ones:
    .fill 32, 1, 1
.Lword_ones:
    .fill 16, 2, 1

# RCX는 RGBA, RDX는 32 이상인 4의 배수. 하위 32비트는 첫 좌표, 상위는 끝 좌표.
.p2align 4
.globl oc_visible
oc_visible:
    # 다음 그림을 주면 그 자리의 알파가 128 미만인 픽셀만 남긴다.
    mov r11, r8
    sub rdx, 32
    xor r8d, r8d
    vpxor ymm1, ymm1, ymm1
.Lfrom_left:
    vmovdqu ymm0, [rcx + r8]
    test r11, r11
    jz .Lalpha_left
    vmovdqu ymm2, [r11 + r8]
    vpsrad ymm2, ymm2, 31
    vpandn ymm0, ymm2, ymm0
.Lalpha_left:
    vpsrld ymm0, ymm0, 24
    vpcmpeqd ymm0, ymm0, ymm1
    vmovmskps eax, ymm0
    xor eax, 255
    jnz .Lgot_left
    cmp r8, rdx
    je .Lempty
    add r8, 32
    cmp r8, rdx
    cmova r8, rdx
    jmp .Lfrom_left
.Lgot_left:
    bsf eax, eax
    shr r8, 2
    add eax, r8d
.Lfrom_right:
    vmovdqu ymm0, [rcx + rdx]
    test r11, r11
    jz .Lalpha_right
    vmovdqu ymm2, [r11 + rdx]
    vpsrad ymm2, ymm2, 31
    vpandn ymm0, ymm2, ymm0
.Lalpha_right:
    vpsrld ymm0, ymm0, 24
    vpcmpeqd ymm0, ymm0, ymm1
    vmovmskps r9d, ymm0
    xor r9d, 255
    jnz .Lgot_right
    xor r10d, r10d
    sub rdx, 32
    cmovb rdx, r10
    jmp .Lfrom_right
.Lgot_right:
    bsr r9d, r9d
    shr rdx, 2
    add edx, r9d
    shl rdx, 32
    or rax, rdx
    vzeroupper
    ret
.Lempty:
    mov rax, -1
    vzeroupper
    ret

.p2align 5
.Lgif_rgb:
    .fill 8, 4, 0x00ffffff
.Lgif_alpha:
    .fill 8, 4, 0xff000000

# 현재 줄(RCX), 보낸 줄(RDX), 다음 줄 또는 0(R8), 바이트 수(R9), 허용 차이
# 바뀐 곳과 다음에 지울 곳을 한 번에 찾는다. 알파의 맨 윗비트가 불투명 표시다.
.p2align 4
.globl oc_gif_update
oc_gif_update:
    vpbroadcastb ymm5, byte ptr [rsp + 40]
    xor r10d, r10d
    xor r11d, r11d
    # 호출자가 마련한 빈칸에 시작 위치와 지우기 표시를 둔다.
    mov dword ptr [rsp + 8], -1
    mov dword ptr [rsp + 12], 0
.Lgif_compare:
    vmovdqu ymm0, [rcx + r10]
    vmovdqu ymm1, [rdx + r10]
    vpxor ymm2, ymm0, ymm1
    vptest ymm2, ymm2
    jz .Lgif_same
    vpsubusb ymm2, ymm0, ymm1
    vpsubusb ymm3, ymm1, ymm0
    vpor ymm2, ymm2, ymm3
    vpsubusb ymm2, ymm2, ymm5
    vpand ymm2, ymm2, [rip + .Lgif_rgb]
    vpxor ymm3, ymm3, ymm3
    vpcmpeqd ymm2, ymm2, ymm3
    # 직전에 불투명한 색을 보냈고 RGB 차이가 기준 안이면 건너뛴다.
    vpsrad ymm3, ymm1, 31
    vpand ymm2, ymm2, ymm3
    vpsrad ymm4, ymm0, 31
    vpandn ymm4, ymm2, ymm4
    vpand ymm0, ymm0, [rip + .Lgif_rgb]
    vpand ymm2, ymm4, [rip + .Lgif_alpha]
    vpor ymm0, ymm0, ymm2
    vpblendvb ymm1, ymm1, ymm0, ymm4
    vmovdqu [rdx + r10], ymm1
    jmp .Lgif_span
.Lgif_same:
    vpand ymm0, ymm0, [rip + .Lgif_rgb]
.Lgif_span:
    vmovdqu [rcx + r10], ymm0
    test r8, r8
    jz .Lgif_bounds
    # 현재 남은 색 중 다음 그림에서 투명해지는 곳을 포함한다.
    vmovdqu ymm2, [r8 + r10]
    vpandn ymm2, ymm2, ymm1
    vmovmskps eax, ymm2
    test eax, eax
    jz .Lgif_bounds
    mov dword ptr [rsp + 12], 0x80000000
    vpor ymm0, ymm0, ymm2
.Lgif_bounds:
    vmovmskps eax, ymm0
    test eax, eax
    jz .Lgif_step
    cmp dword ptr [rsp + 8], -1
    jne .Lgif_end
    bsf r11d, eax
    lea r11d, [r10 + r11*4]
    mov dword ptr [rsp + 8], r11d
.Lgif_end:
    bsr r11d, eax
    lea r11d, [r10 + r11*4]
.Lgif_step:
    add r10, 32
    cmp r10, r9
    jb .Lgif_compare
    # 아래 32비트에 첫 픽셀, 위에 마지막 픽셀의 바이트 위치와 지우기 표시
    mov eax, dword ptr [rsp + 8]
    or r11d, [rsp + 12]
    shl r11, 32
    or rax, r11
    vzeroupper
    ret
