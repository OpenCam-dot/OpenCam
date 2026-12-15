# 세 줄(RCX, RDX, R8)에서 왼쪽·가운데·오른쪽을 읽는다.
# 열마다 작은 값, 가운데 값, 큰 값 순서로 줄 세운다.
.macro oc_sort a,b,c
    vpminub ymm9, \a, \b
    vpmaxub \b, \a, \b
    vpminub \a, ymm9, \c
    vpminub ymm10, \b, \c
    vpmaxub \c, \b, \c
    vpmaxub \b, ymm9, ymm10
.endm
2:
    vmovdqu ymm0, [rcx]
    vmovdqu ymm1, [rdx]
    vmovdqu ymm2, [r8]
    vmovdqu ymm3, [rcx + 4]
    vmovdqu ymm4, [rdx + 4]
    vmovdqu ymm5, [r8 + 4]
    vmovdqu ymm6, [rcx + 8]
    vmovdqu ymm7, [rdx + 8]
    vmovdqu ymm8, [r8 + 8]
    vmovdqa ymm11, ymm4
    oc_sort ymm0,ymm1,ymm2
    oc_sort ymm3,ymm4,ymm5
    oc_sort ymm6,ymm7,ymm8

    # 작은 값 중 최대, 가운데 값 중 가운데, 큰 값 중 최소를 뽑는다.
    vpmaxub ymm0, ymm0, ymm3
    vpmaxub ymm0, ymm0, ymm6
    vpminub ymm2, ymm2, ymm5
    vpminub ymm2, ymm2, ymm8
    vpminub ymm3, ymm1, ymm4
    vpmaxub ymm1, ymm1, ymm4
    vpminub ymm1, ymm1, ymm7
    vpmaxub ymm1, ymm1, ymm3
    # 이 세 값의 가운데가 아홉 값의 가운데다.
    vpminub ymm3, ymm0, ymm1
    vpmaxub ymm0, ymm0, ymm1
    vpminub ymm0, ymm0, ymm2
    vpmaxub ymm0, ymm0, ymm3
    # 알파는 가운데 픽셀의 것을 쓴다.
    vpsrld ymm11, ymm11, 24
    vpslld ymm11, ymm11, 24
    vpslld ymm0, ymm0, 8
    vpsrld ymm0, ymm0, 8
    vpor ymm0, ymm0, ymm11
    vmovdqu [r9 + 4], ymm0
    add rcx, 32
    add rdx, 32
    add r8, 32
    add r9, 32
    sub rax, 32
    jnz 2b
.purgem oc_sort
