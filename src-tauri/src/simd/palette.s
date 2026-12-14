.text
.p2align 4
.globl oc_nearest
oc_nearest:
    # R8에 초록·빨강·파랑·0을 16비트씩 받는다.
    vmovd xmm0, r8d
    vpbroadcastd ymm0, xmm0
    shr r8, 32
    vmovd xmm1, r8d
    vpbroadcastd ymm1, xmm1
    vmovd xmm2, r9d
    vpbroadcastd ymm2, xmm2
    vpcmpeqd ymm3, ymm3, ymm3
.Lpalette:
    # 한 묶음의 8색에 대해 각 채널 차이의 제곱을 더한다.
    vpsubw ymm4, ymm0, [rcx]
    vpsubw ymm5, ymm1, [rcx + 32]
    vpmaddwd ymm4, ymm4, ymm4
    vpmaddwd ymm5, ymm5, ymm5
    vpaddd ymm4, ymm4, ymm5
    # 하위 9비트에 기존 탐색 순서를 넣어 거리가 같을 때 같은 색을 고른다.
    vpslld ymm4, ymm4, 9
    vmovdqu ymm5, [rcx + 64]
    vpsubd ymm5, ymm5, ymm2
    vpabsd ymm5, ymm5
    vpsrld ymm5, ymm5, 1
    vpor ymm4, ymm4, ymm5
    vpminud ymm3, ymm3, ymm4
    add rcx, 96
    dec rdx
    jnz .Lpalette
    vextracti128 xmm4, ymm3, 1
    vpminud xmm3, xmm3, xmm4
    vpshufd xmm4, xmm3, 0x4e
    vpminud xmm3, xmm3, xmm4
    vpshufd xmm4, xmm3, 0xb1
    vpminud xmm3, xmm3, xmm4
    vmovd eax, xmm3
    and eax, 511
    vzeroupper
    ret

# 같은 팔레트에서 많은 색을 찾을 때 쓴다. 빨강·파랑 쌍, 초록 값에 해당하는 표 한 줄,
# 32색 묶음 수, 찾을 빨강·파랑 쌍을 받는다. 두 색의 거리에 공통인 항은 비교에서 뺀다.
.p2align 4
.globl oc_nearest_table
oc_nearest_table:
    vmovd xmm0, r9d
    vpbroadcastd ymm0, xmm0
    vpcmpeqd ymm1, ymm1, ymm1
    vpsrld ymm1, ymm1, 1
    vmovdqa ymm2, ymm1
.p2align 4
.Lpalette_table:
    .irp off, 0, 64
        vpmaddwd ymm3, ymm0, [rcx + \off]
        vpmaddwd ymm4, ymm0, [rcx + \off + 32]
        # 하위 9비트를 남기고 2 × (빨강 곱 + 파랑 곱)을 뺀다.
        vpslld ymm3, ymm3, 10
        vpslld ymm4, ymm4, 10
        vmovdqu ymm5, [rdx + \off]
        vpsubd ymm3, ymm5, ymm3
        vmovdqu ymm5, [rdx + \off + 32]
        vpsubd ymm4, ymm5, ymm4
        vpminsd ymm1, ymm1, ymm3
        vpminsd ymm2, ymm2, ymm4
    .endr
    add rcx, 128
    add rdx, 128
    dec r8
    jnz .Lpalette_table
    vpminsd ymm1, ymm1, ymm2
    vextracti128 xmm2, ymm1, 1
    vpminsd xmm1, xmm1, xmm2
    vpshufd xmm2, xmm1, 0x4e
    vpminsd xmm1, xmm1, xmm2
    vpshufd xmm2, xmm1, 0xb1
    vpminsd xmm1, xmm1, xmm2
    vmovd eax, xmm1
    and eax, 511
    vzeroupper
    ret
