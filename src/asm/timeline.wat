(module
  ;; 편집 화면 한 곳에서만 잠깐 쓰는 16MiB 한도의 작업 공간이다.
  (memory (export "memory") 0 256)

  ;; 앞에 0을 둔 n개의 재생 시간을 같은 자리에서 누적한다.
  (func (export "prefix") (param $n i32)
    (local $p i32) (local $sum f64)
    (f64.store (i32.const 0) (f64.const 0))
    (block $end
      (loop $next
        (br_if $end (i32.ge_u (local.get $p) (i32.shl (local.get $n) (i32.const 3))))
        (local.set $p (i32.add (local.get $p) (i32.const 8)))
        (local.set $sum (f64.add (local.get $sum) (f64.load (local.get $p))))
        (f64.store (local.get $p) (local.get $sum))
        (br $next))))

  ;; 선택 범위 양 끝을 앞의 두 칸에 쓴다. n은 2 이상이다.
  (func (export "bounds") (param $n i32)
    (local $p i32) (local $lo v128) (local $hi v128) (local $v v128)
    (local.set $lo (v128.load64_splat (i32.const 0)))
    (local.set $hi (local.get $lo))
    (loop $next
      (local.set $v (v128.load (local.get $p)))
      (local.set $lo (f64x2.pmin (local.get $lo) (local.get $v)))
      (local.set $hi (f64x2.pmax (local.get $hi) (local.get $v)))
      (local.set $p (i32.add (local.get $p) (i32.const 16)))
      (br_if $next (i32.lt_u (i32.add (local.get $p) (i32.const 8)) (i32.shl (local.get $n) (i32.const 3)))))
    (if (i32.and (local.get $n) (i32.const 1))
      (then
        (local.set $v (v128.load64_splat (local.get $p)))
        (local.set $lo (f64x2.pmin (local.get $lo) (local.get $v)))
        (local.set $hi (f64x2.pmax (local.get $hi) (local.get $v)))))
    (f64.store (i32.const 0) (f64.min (f64x2.extract_lane 0 (local.get $lo)) (f64x2.extract_lane 1 (local.get $lo))))
    (f64.store (i32.const 8) (f64.max (f64x2.extract_lane 0 (local.get $hi)) (f64x2.extract_lane 1 (local.get $hi)))))

  ;; 입력 뒤에 구간별 시작·끝을 쌍으로 적는다. 정렬이 필요하면 -1을 돌려준다.
  (func (export "runs") (param $n i32) (result i32)
    (local $p i32) (local $out i32) (local $limit i32) (local $last f64) (local $v f64)
    (local.set $limit (i32.shl (local.get $n) (i32.const 3)))
    (local.set $out (local.get $limit))
    (local.set $last (f64.load (i32.const 0)))
    (f64.store (local.get $out) (local.get $last))
    (block $end
      (loop $next
        (local.set $p (i32.add (local.get $p) (i32.const 8)))
        (br_if $end (i32.ge_u (local.get $p) (local.get $limit)))
        (local.set $v (f64.load (local.get $p)))
        (if (i32.eqz (f64.le (local.get $last) (local.get $v))) (then (return (i32.const -1))))
        (if (f64.gt (local.get $v) (f64.add (local.get $last) (f64.const 1)))
          (then
            (f64.store offset=8 (local.get $out) (local.get $last))
            (local.set $out (i32.add (local.get $out) (i32.const 16)))
            (f64.store (local.get $out) (local.get $v))))
        (local.set $last (local.get $v))
        (br $next)))
    (f64.store offset=8 (local.get $out) (local.get $last))
    (i32.add (i32.const 1) (i32.shr_u (i32.sub (local.get $out) (local.get $limit)) (i32.const 4))))

  ;; 한 프레임에 한 바이트. 이전 프레임과 달라진 이름표만 돌려준다.
  ;; 상위 24비트는 프레임 번호, 하위 8비트는 켜지거나 꺼진 효과다.
  (func (export "changes") (param $n i32) (param $base i32) (result i32)
    (local $i i32) (local $out i32) (local $prev i32) (local $now i32) (local $diff i32)
    (local.set $out (local.get $base))
    (loop $next
      (if (i32.lt_u (local.get $i) (local.get $n))
        (then (local.set $now (i32.load8_u (local.get $i))))
        (else (local.set $now (i32.const 0))))
      (local.set $diff (i32.xor (local.get $prev) (local.get $now)))
      (if (local.get $diff)
        (then
          (i32.store (local.get $out) (i32.or (i32.shl (local.get $i) (i32.const 8)) (local.get $diff)))
          (local.set $out (i32.add (local.get $out) (i32.const 4)))
          (local.set $prev (local.get $now))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $next (i32.le_u (local.get $i) (local.get $n))))
    (i32.shr_u (i32.sub (local.get $out) (local.get $base)) (i32.const 2)))
)
