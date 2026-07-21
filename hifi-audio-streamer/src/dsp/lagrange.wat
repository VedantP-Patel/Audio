(module
  (memory (export "memory") 128) ;; 8MB of memory for large 192kHz ring buffers

  ;; Single sample 6-point 5th-order Lagrange polynomial interpolation (double precision f64)
  (func $interpolate6 (export "interpolate6")
    (param $x_m2 f64) (param $x_m1 f64) (param $x_0 f64)
    (param $x_p1 f64) (param $x_p2 f64) (param $x_p3 f64)
    (param $t f64)
    (result f64)
    (local $w_m2 f64) (local $w_m1 f64) (local $w_0 f64)
    (local $w_p1 f64) (local $w_p2 f64) (local $w_p3 f64)
    (local $tm1 f64) (local $tm2 f64) (local $tm3 f64)
    (local $tp1 f64) (local $tp2 f64)

    (local.set $tm1 (f64.sub (local.get $t) (f64.const 1.0)))
    (local.set $tm2 (f64.sub (local.get $t) (f64.const 2.0)))
    (local.set $tm3 (f64.sub (local.get $t) (f64.const 3.0)))
    (local.set $tp1 (f64.add (local.get $t) (f64.const 1.0)))
    (local.set $tp2 (f64.add (local.get $t) (f64.const 2.0)))

    (local.set $w_m2
      (f64.mul
        (f64.mul
          (f64.mul
            (f64.mul (f64.neg (local.get $t)) (local.get $tm1))
            (local.get $tm2)
          )
          (f64.mul (local.get $tm3) (local.get $tp1))
        )
        (f64.const 0.008333333333333333)
      )
    )

    (local.set $w_m1
      (f64.mul
        (f64.mul
          (f64.mul
            (f64.mul (local.get $t) (local.get $tm1))
            (local.get $tm2)
          )
          (f64.mul (local.get $tm3) (local.get $tp2))
        )
        (f64.const 0.041666666666666664)
      )
    )

    (local.set $w_0
      (f64.mul
        (f64.mul
          (f64.mul
            (f64.mul (f64.neg (local.get $tm1)) (local.get $tm2))
            (local.get $tm3)
          )
          (f64.mul (local.get $tp1) (local.get $tp2))
        )
        (f64.const 0.08333333333333333)
      )
    )

    (local.set $w_p1
      (f64.mul
        (f64.mul
          (f64.mul
            (f64.mul (local.get $t) (local.get $tm2))
            (local.get $tm3)
          )
          (f64.mul (local.get $tp1) (local.get $tp2))
        )
        (f64.const 0.08333333333333333)
      )
    )

    (local.set $w_p2
      (f64.mul
        (f64.mul
          (f64.mul
            (f64.mul (f64.neg (local.get $t)) (local.get $tm1))
            (local.get $tm3)
          )
          (f64.mul (local.get $tp1) (local.get $tp2))
        )
        (f64.const 0.041666666666666664)
      )
    )

    (local.set $w_p3
      (f64.mul
        (f64.mul
          (f64.mul
            (f64.mul (local.get $t) (local.get $tm1))
            (local.get $tm2)
          )
          (f64.mul (local.get $tp1) (local.get $tp2))
        )
        (f64.const 0.008333333333333333)
      )
    )

    (f64.add
      (f64.add
        (f64.add
          (f64.mul (local.get $x_m2) (local.get $w_m2))
          (f64.mul (local.get $x_m1) (local.get $w_m1))
        )
        (f64.add
          (f64.mul (local.get $x_0) (local.get $w_0))
          (f64.mul (local.get $x_p1) (local.get $w_p1))
        )
      )
      (f64.add
        (f64.mul (local.get $x_p2) (local.get $w_p2))
        (f64.mul (local.get $x_p3) (local.get $w_p3))
      )
    )
  )

  ;; Batch 6-point Lagrange interpolation & soft limiting across an entire block
  (func $batch_interpolate (export "batch_interpolate")
    (param $ringL_offset i32) (param $ringR_offset i32)
    (param $outL_offset i32) (param $outR_offset i32)
    (param $bufMask i32)
    (param $readIdxFloat f64) (param $readStep f64)
    (param $frameCount i32) (param $gain f64) (param $hasStereo i32)
    (result f64)

    (local $i i32)
    (local $idxInt i32) (local $idx0 i32)
    (local $idxM2 i32) (local $idxM1 i32)
    (local $idxP1 i32) (local $idxP2 i32) (local $idxP3 i32)
    (local $t f64)
    (local $w_m2 f64) (local $w_m1 f64) (local $w_0 f64)
    (local $w_p1 f64) (local $w_p2 f64) (local $w_p3 f64)
    (local $tm1 f64) (local $tm2 f64) (local $tm3 f64)
    (local $tp1 f64) (local $tp2 f64)
    (local $interpL f64) (local $interpR f64)
    (local $dL f64) (local $dR f64)
    (local $bufSizeFloat f64)

    (local.set $i (i32.const 0))
    (local.set $bufSizeFloat (f64.convert_i32_s (i32.add (local.get $bufMask) (i32.const 1))))

    (block $break
      (loop $loop
        (br_if $break (i32.ge_s (local.get $i) (local.get $frameCount)))

        (local.set $idxInt (i32.trunc_f64_s (local.get $readIdxFloat)))
        (local.set $idx0 (i32.and (local.get $idxInt) (local.get $bufMask)))
        (local.set $t (f64.sub (local.get $readIdxFloat) (f64.convert_i32_s (local.get $idxInt))))

        ;; Compute indices with two's complement bitwise AND wrapping
        (local.set $idxM2 (i32.and (i32.sub (local.get $idx0) (i32.const 2)) (local.get $bufMask)))
        (local.set $idxM1 (i32.and (i32.sub (local.get $idx0) (i32.const 1)) (local.get $bufMask)))
        (local.set $idxP1 (i32.and (i32.add (local.get $idx0) (i32.const 1)) (local.get $bufMask)))
        (local.set $idxP2 (i32.and (i32.add (local.get $idx0) (i32.const 2)) (local.get $bufMask)))
        (local.set $idxP3 (i32.and (i32.add (local.get $idx0) (i32.const 3)) (local.get $bufMask)))

        ;; Compute weights if t != 0
        (if (f64.ne (local.get $t) (f64.const 0.0))
          (then
            (local.set $tm1 (f64.sub (local.get $t) (f64.const 1.0)))
            (local.set $tm2 (f64.sub (local.get $t) (f64.const 2.0)))
            (local.set $tm3 (f64.sub (local.get $t) (f64.const 3.0)))
            (local.set $tp1 (f64.add (local.get $t) (f64.const 1.0)))
            (local.set $tp2 (f64.add (local.get $t) (f64.const 2.0)))

            (local.set $w_m2 (f64.mul (f64.mul (f64.mul (f64.mul (f64.neg (local.get $t)) (local.get $tm1)) (local.get $tm2)) (f64.mul (local.get $tm3) (local.get $tp1))) (f64.const 0.008333333333333333)))
            (local.set $w_m1 (f64.mul (f64.mul (f64.mul (f64.mul (local.get $t) (local.get $tm1)) (local.get $tm2)) (f64.mul (local.get $tm3) (local.get $tp2))) (f64.const 0.041666666666666664)))
            (local.set $w_0  (f64.mul (f64.mul (f64.mul (f64.mul (f64.neg (local.get $tm1)) (local.get $tm2)) (local.get $tm3)) (f64.mul (local.get $tp1) (local.get $tp2))) (f64.const 0.08333333333333333)))
            (local.set $w_p1 (f64.mul (f64.mul (f64.mul (f64.mul (local.get $t) (local.get $tm2)) (local.get $tm3)) (f64.mul (local.get $tp1) (local.get $tp2))) (f64.const 0.08333333333333333)))
            (local.set $w_p2 (f64.mul (f64.mul (f64.mul (f64.mul (f64.neg (local.get $t)) (local.get $tm1)) (local.get $tm3)) (f64.mul (local.get $tp1) (local.get $tp2))) (f64.const 0.041666666666666664)))
            (local.set $w_p3 (f64.mul (f64.mul (f64.mul (f64.mul (local.get $t) (local.get $tm1)) (local.get $tm2)) (f64.mul (local.get $tp1) (local.get $tp2))) (f64.const 0.008333333333333333)))

            ;; interpL
            (local.set $interpL
              (f64.mul
                (f64.add
                  (f64.add
                    (f64.add
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringL_offset) (i32.shl (local.get $idxM2) (i32.const 2))))) (local.get $w_m2))
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringL_offset) (i32.shl (local.get $idxM1) (i32.const 2))))) (local.get $w_m1))
                    )
                    (f64.add
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringL_offset) (i32.shl (local.get $idx0) (i32.const 2))))) (local.get $w_0))
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringL_offset) (i32.shl (local.get $idxP1) (i32.const 2))))) (local.get $w_p1))
                    )
                  )
                  (f64.add
                    (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringL_offset) (i32.shl (local.get $idxP2) (i32.const 2))))) (local.get $w_p2))
                    (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringL_offset) (i32.shl (local.get $idxP3) (i32.const 2))))) (local.get $w_p3))
                  )
                )
                (local.get $gain)
              )
            )

            ;; interpR
            (local.set $interpR
              (f64.mul
                (f64.add
                  (f64.add
                    (f64.add
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringR_offset) (i32.shl (local.get $idxM2) (i32.const 2))))) (local.get $w_m2))
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringR_offset) (i32.shl (local.get $idxM1) (i32.const 2))))) (local.get $w_m1))
                    )
                    (f64.add
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringR_offset) (i32.shl (local.get $idx0) (i32.const 2))))) (local.get $w_0))
                      (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringR_offset) (i32.shl (local.get $idxP1) (i32.const 2))))) (local.get $w_p1))
                    )
                  )
                  (f64.add
                    (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringR_offset) (i32.shl (local.get $idxP2) (i32.const 2))))) (local.get $w_p2))
                    (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringR_offset) (i32.shl (local.get $idxP3) (i32.const 2))))) (local.get $w_p3))
                  )
                )
                (local.get $gain)
              )
            )
          )
          (else
            ;; Exact sample pass-through when t == 0
            (local.set $interpL (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringL_offset) (i32.shl (local.get $idx0) (i32.const 2))))) (local.get $gain)))
            (local.set $interpR (f64.mul (f64.promote_f32 (f32.load (i32.add (local.get $ringR_offset) (i32.shl (local.get $idx0) (i32.const 2))))) (local.get $gain)))
          )
        )

        ;; Soft Limiter L
        (if (f64.gt (local.get $interpL) (f64.const 0.999))
          (then
            (local.set $dL (f64.sub (local.get $interpL) (f64.const 0.999)))
            (local.set $interpL (f64.add (f64.const 0.999) (f64.div (local.get $dL) (f64.add (f64.const 1.0) (f64.mul (local.get $dL) (local.get $dL))))))
          )
          (else
            (if (f64.lt (local.get $interpL) (f64.const -0.999))
              (then
                (local.set $dL (f64.add (local.get $interpL) (f64.const 0.999)))
                (local.set $interpL (f64.add (f64.const -0.999) (f64.div (local.get $dL) (f64.add (f64.const 1.0) (f64.mul (local.get $dL) (local.get $dL))))))
              )
            )
          )
        )

        ;; Soft Limiter R
        (if (f64.gt (local.get $interpR) (f64.const 0.999))
          (then
            (local.set $dR (f64.sub (local.get $interpR) (f64.const 0.999)))
            (local.set $interpR (f64.add (f64.const 0.999) (f64.div (local.get $dR) (f64.add (f64.const 1.0) (f64.mul (local.get $dR) (local.get $dR))))))
          )
          (else
            (if (f64.lt (local.get $interpR) (f64.const -0.999))
              (then
                (local.set $dR (f64.add (local.get $interpR) (f64.const 0.999)))
                (local.set $interpR (f64.add (f64.const -0.999) (f64.div (local.get $dR) (f64.add (f64.const 1.0) (f64.mul (local.get $dR) (local.get $dR))))))
              )
            )
          )
        )

        ;; Store to outputs
        (if (i32.eq (local.get $hasStereo) (i32.const 1))
          (then
            (f32.store (i32.add (local.get $outL_offset) (i32.shl (local.get $i) (i32.const 2))) (f32.demote_f64 (local.get $interpL)))
            (f32.store (i32.add (local.get $outR_offset) (i32.shl (local.get $i) (i32.const 2))) (f32.demote_f64 (local.get $interpR)))
          )
          (else
            (f32.store (i32.add (local.get $outL_offset) (i32.shl (local.get $i) (i32.const 2))) (f32.demote_f64 (f64.mul (f64.add (local.get $interpL) (local.get $interpR)) (f64.const 0.5))))
          )
        )

        ;; Advance readIdxFloat
        (local.set $readIdxFloat (f64.add (local.get $readIdxFloat) (local.get $readStep)))
        (if (f64.ge (local.get $readIdxFloat) (local.get $bufSizeFloat))
          (then
            (local.set $readIdxFloat (f64.sub (local.get $readIdxFloat) (local.get $bufSizeFloat)))
          )
        )

        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $loop)
      )
    )

    (local.get $readIdxFloat)
  )
)
