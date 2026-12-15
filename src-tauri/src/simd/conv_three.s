# 한 입력에서 본 왼쪽 출력은 오른쪽 가중치, 오른쪽 출력은 왼쪽 가중치를 쓴다.
# 입력 채널마다 4, 9, 16, 32개씩 처리한다. 9번째는 한 칸만 읽어 다음 채널을 침범하지 않는다.
.macro oc_group op, pos, reg, off, kind, mul, tmp, move
.ifc \op,load
    \move \reg, [rcx + \pos * {width} * 4 + \off]
.endif
.ifc \op,add
    vmul\kind \tmp, \mul, [r8 + r10 + (2 - \pos) * {stride} + \off]
    vadd\kind \reg, \reg, \tmp
.endif
.ifc \op,store
    \move [rcx + \pos * {width} * 4 + \off], \reg
.endif
.endm
.macro oc_cell op, pos, a, b, c, d
.if {width} == 4
    oc_group \op, \pos, xmm\a, 0, ps, xmm12, xmm13, vmovups
.else
    oc_group \op, \pos, ymm\a, 0, ps, ymm12, ymm13, vmovups
.endif
.if {width} == 9
    oc_group \op, \pos, xmm\b, 32, ss, xmm12, xmm13, vmovss
.elseif {width} >= 16
    oc_group \op, \pos, ymm\b, 32, ps, ymm12, ymm13, vmovups
.endif
.if {width} == 32
    oc_group \op, \pos, ymm\c, 64, ps, ymm12, ymm13, vmovups
    oc_group \op, \pos, ymm\d, 96, ps, ymm12, ymm13, vmovups
.endif
.endm
.macro oc_triple op
    oc_cell \op, 0, 0,1,2,3
    oc_cell \op, 1, 4,5,6,7
    oc_cell \op, 2, 8,9,10,11
.endm
2:
oc_triple load
xor r10d, r10d
3:
test dword ptr [rdx], 0x7fffffff
jz 4f
vbroadcastss ymm12, [rdx]
oc_triple add
4:
add rdx, 4
add r10, {width} * 4
cmp r10, {stride}
jb 3b
oc_triple store
add rcx, {width} * 4
dec r9
jnz 2b
.purgem oc_group
.purgem oc_cell
.purgem oc_triple
