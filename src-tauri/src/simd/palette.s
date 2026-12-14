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
