# 네 픽셀씩 세로로 합친 값을 평균 내고 다음 줄의 합을 만든다.
# RCX는 16비트 누적값, RDX와 R8은 더할 줄과 뺄 줄, R9는 출력이다.
# n=2×반지름+1, 합은 65536 미만. 역수의 내림 때문에 몫은 최대 1만큼 작을 수 있다.
vmovd xmm0, r10d
vpbroadcastw ymm0, xmm0
vmovd xmm1, r11d
vpbroadcastw ymm1, xmm1
vpcmpeqw ymm2, ymm2, ymm2
vpaddw ymm2, ymm0, ymm2
2:
    vmovdqu ymm3, [rcx]
    vpmulhuw ymm4, ymm3, ymm1
    vpmullw ymm5, ymm4, ymm0
    vpsubw ymm5, ymm3, ymm5
    # 나머지가 n 이상이면 몫을 1만큼 올린다. 나머지는 2n 미만이다.
    vpcmpgtw ymm5, ymm5, ymm2
    vpsubw ymm4, ymm4, ymm5
    vextracti128 xmm5, ymm4, 1
    vpackuswb xmm4, xmm4, xmm5
    vmovdqu [r9], xmm4
    vpmovzxbw ymm4, xmmword ptr [rdx]
    vpmovzxbw ymm5, xmmword ptr [r8]
    vpsubw ymm3, ymm3, ymm5
    vpaddw ymm3, ymm3, ymm4
    vmovdqu [rcx], ymm3
    add rcx, 32
    add rdx, 16
    add r8, 16
    add r9, 16
    sub rax, 16
    jnz 2b
