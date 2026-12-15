use super::compare::disposal_span;
use super::*;

// 같은 입력으로 CPU와 빌드 옵션을 바꿔 가며 비교한다.
fn bytes(len: usize, seed: u32) -> Vec<u8> {
    let mut s = seed;
    (0..len)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as u8
        })
        .collect()
}

#[test]
fn color_restore_preserves_alpha_and_rounding() {
    for n in (0..=35).chain([123, 1024, 4099]) {
        let mut px = bytes(n * 4, 9713);
        let light: Vec<_> = (0..n)
            .map(|i| match i % 17 {
                0 => -1.,
                1 => 1.13,
                2 => f32::NAN,
                3 => 0.5,
                _ => ((i * 47) % 256) as f32 / 255.,
            })
            .collect();
        let mut expected = px.clone();
        for (p, &v) in expected.as_chunks_mut::<4>().0.iter_mut().zip(&light) {
            let (r, g, b) = (p[0] as f32 / 255., p[1] as f32 / 255., p[2] as f32 / 255.);
            let old = 0.299 * r + 0.587 * g + 0.114 * b;
            let (cr, cb) = ((r - old) * 0.713, (b - old) * 0.564);
            let y = v.clamp(0., 1.);
            let rgb = [y + 1.403 * cr, y - 0.714 * cr - 0.344 * cb, y + 1.773 * cb];
            p[..3].copy_from_slice(&rgb.map(|c| (c * 255.).round() as u8));
        }
        restore_color(&mut px, &light);
        assert_eq!(px, expected, "길이 {n}");
    }
}

#[test]
fn three_positions_match_independent_convolutions() {
    for (ci, co) in [(64, 32), (32, 16), (32, 9), (32, 4)] {
        let kernel: Vec<_> = bytes(ci * co * 3, 832).iter().map(|&b| b as f32 / 127. - 1.).collect();
        for w in [1usize, 2, 3, 4, 11, 127, 257] {
            let input: Vec<_> = bytes(w * ci, 425).iter().map(|&b| (b as f32 / 82. - 1.).max(0.)).collect();
            let mut out = vec![0.957; w * co];
            let mut expected = out.clone();
            for (x, pixel) in expected.chunks_exact_mut(co).enumerate() {
                for i in x.saturating_sub(1)..(x + 2).min(w) {
                    let offset = (1 + i - x) * ci * co;
                    for c in 0..ci {
                        let val = input[i * ci + c];
                        for j in 0..co {
                            pixel[j] += val * kernel[offset + c * co + j];
                        }
                    }
                }
            }
            if conv_three(&mut out, &input, &kernel, ci, co) {
                assert_eq!(out, expected, "너비 {w}, 채널 {ci} → {co}");
            } else {
                assert!(out.iter().all(|&v| v == 0.957));
            }
        }
    }
}

#[test]
fn radial_weights_match_each_pixel_including_half_steps() {
    for w in (0..=39).chain([127, 128, 129, 255, 1920]) {
        let src = bytes(w * 4, 440);
        let other = bytes(w * 4, 387);
        let dx: Vec<_> = (0..w).map(|i| (i as f32 / w as f32 * 2.5).powi(2)).collect();
        for dy in [0., 0.27, 1., 2.97, 4.] {
            for style in [Shade::Vignette(2.1, 0.817), Shade::Iris(0.42), Shade::Shadow(1.85, 0.55)] {
                let mut got = src.clone();
                let mut want = src.clone();
                let soft = matches!(style, Shade::Iris(_)).then_some(other.as_slice());
                for (x, p) in want.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let d = (dx[x] + dy).sqrt();
                    let weight = match style {
                        Shade::Vignette(r, a) => {
                            let t = ((d / r - 0.35) / 0.65).clamp(0., 1.);
                            1. - a * t * t * (3. - 2. * t)
                        }
                        Shade::Iris(f) => {
                            let t = ((d - 1.) / f).clamp(0., 1.);
                            t * t * (3. - 2. * t)
                        }
                        Shade::Shadow(r, a) => {
                            let t = (1. - d / r).clamp(0., 1.);
                            1. - a * t * t
                        }
                    };
                    for i in 0..3 {
                        let v = p[i] as f32;
                        let c = if soft.is_some() { v + (other[x * 4 + i] as f32 - v) * weight } else { v * weight };
                        p[i] = c.round() as u8;
                    }
                }
                shade_row(&mut got, soft, &dx, dy, style);
                assert_eq!(got, want, "너비 {w}, 세로 거리 제곱 {dy}");
            }
        }
    }
}

#[test]
fn sampled_changes_use_the_first_column_and_complete_pixels_only() {
    for w in (0..=93).chain([157, 491, 1919, 3840]) {
        let a = bytes(w * 4 + 3, 81);
        let mut b = a.clone();
        for (i, v) in b.iter_mut().enumerate() {
            let delta = [0, 20, 21, 255][(i * 137 / 37) % 4];
            *v = v.saturating_sub(delta);
        }
        for step in (1..=19).chain([31, 57, 96, usize::MAX]) {
            let expected =
                (0..w).step_by(step).filter(|&x| (0..4).any(|c| a[4 * x + c].abs_diff(b[4 * x + c]) > 20)).count();
            assert_eq!(sampled_changes(&a, &b, step), expected, "너비 {w}, 간격 {step}");
        }
    }
}

#[test]
fn palette_keeps_first_tie_and_counts_alpha_twice() {
    let input = bytes(4 * 273, 675);
    let mut target = bytes(4 * 257, 945);
    let from = input.as_chunks::<4>().0;
    let to = target.as_chunks_mut::<4>().0;
    to[0] = from[0];
    to[10] = from[0];
    for n in (0..19).chain([31, 63, 99, 249, 255, 256]) {
        let actual = palette_map(from, &to[..n]);
        for (p, &i) in from.iter().zip(&actual) {
            let want = (0..n)
                .min_by_key(|&j| {
                    [0, 1, 2, 3, 3].into_iter().map(|c| u32::from(p[c].abs_diff(to[j][c])).pow(2)).sum::<u32>()
                })
                .unwrap_or(0);
            assert_eq!(i as usize, want, "팔레트 크기 {n}");
        }
        assert_eq!(actual[0], 0);
    }
}

#[test]
fn gif_edges_keep_hidden_rgb_and_block_boundaries() {
    for n in (0..=132).chain([255, 256, 257, 4095, 4096, 4097, 8194]) {
        for span in [1, 2, 5, 8, 15, 63, 64, 65, 129, 4097, 10000] {
            let px: Vec<_> = (0..n)
                .map(|i| match i / span % 4 {
                    0 => [i as u8, 1, 2, 0],
                    1 => [11, 22, 33, 1],
                    2 => [11, 22, 33, 255],
                    _ => [11, 22, 34, 255],
                })
                .collect();
            let expected: Vec<_> = (1..=n).filter(|&i| i == n || i % span == 0).collect();
            assert_eq!(gif_edges(&px).collect::<Vec<_>>(), expected);
            if span == 1 || span >= 16 {
                assert_eq!(prefer_gif_edges(&px), span >= 16 && prefix::<256>(n) > 0);
            }
        }
    }
}

#[test]
fn pixel_reduction_keeps_alpha_and_partial_rows() {
    for w in 1..=43u32 {
        for k in [2, 3, 4] {
            let src = (w * k, 5 * k);
            let dst = (w, 5);
            let input = bytes((src.0 * src.1 * 4) as usize, 131);
            if let Some(actual) = reduce_pixels(&input, src, dst) {
                for (i, p) in actual.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    let col = (x * 2 + 1) * src.0 / (dst.0 * 2);
                    let row = (y * 2 + 1) * src.1 / (dst.1 * 2);
                    assert_eq!(p, &input[((row * src.0 + col) * 4) as usize..][..4]);
                }
            } else {
                assert_eq!(prefix::<8>(w as usize), 0);
            }
            assert!(reduce_pixels(&input[1..], src, dst).is_none());
        }
    }
    assert!(reduce_pixels(&[], (0, 0), (0, 0)).is_none());
    assert!(reduce_pixels(&[0; 64], (8, 2), (16, 2)).is_none());
    assert!(reduce_pixels(&[0; 640], (40, 4), (8, 1)).is_none());
    let large = vec![0; 1024 * 1026 * 4];
    assert!(reduce_pixels(&large, (1024, 1026), (512, 513)).is_none());
    let boundary = reduce_pixels(&large[..1024 * 1024 * 4], (1024, 1024), (512, 512));
    assert_eq!(boundary.is_some(), prefix::<8>(512) > 0);
}

#[test]
fn screen_rows_keep_color_order_and_set_opaque_alpha() {
    for w in 0..=191 {
        let src = bytes(w * 4, 159);
        let mut dest = vec![0; 12 * w];
        lens_row(&src, &mut dest);
        for (i, &p) in dest.as_chunks::<4>().0.iter().enumerate() {
            let j = i / 3 * 4;
            assert_eq!(p, [src[j], src[j + 1], src[j + 2], 255]);
        }
        let input = &src[..w * 3];
        for flip in [false, true] {
            let mut dest = vec![0; 4 * w];
            unpack_rgb(input, &mut dest, flip);
            for (&p, c) in dest.as_chunks::<4>().0.iter().zip(input.as_chunks::<3>().0) {
                assert_eq!(p, if flip { [c[2], c[1], c[0], 255] } else { [c[0], c[1], c[2], 255] });
            }
        }
    }
}

#[test]
fn glyph_key_and_smoothing_honor_edges_and_alpha() {
    for w in 0..=143 {
        let a = bytes(w * 4, 83);
        let b = bytes(w * 4, 710);
        let c = bytes(w * 4, 529);
        let mask = bytes(w, 1491);
        let mut px = b.clone();
        if w >= 2 {
            let mut spread = vec![0; (w - 2) * 4];
            spread_row(&a, &mut spread);
            for (i, &v) in spread.iter().enumerate() {
                assert_eq!(v, ((a[i] as u16 + a[i + 4] as u16 + a[i + 8] as u16) / 3) as u8);
            }
        }
        glyph_row(&mut px, &mask, [211, 44, 163]);
        for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(&p[..3], if mask[i] >= 128 { &[211, 44, 163] } else { &[0; 3] });
            assert_eq!(p[3], b[i * 4 + 3]);
        }
        for distance in [0., 17., 55.75, 129., 441.7] {
            let expected: Vec<_> = b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    let sum = p.iter().zip([32, 44, 71]).map(|(&v, k)| (v as i32 - k).pow(2)).sum::<i32>();
                    if (sum as f32).sqrt() <= distance { 255 } else { 0 }
                })
                .collect();
            assert_eq!(key_mask(&b, [32, 44, 71], distance), expected);
        }
        for span in [0..w, w / 5..w * 4 / 5, w / 2..w, 0..w / 2] {
            let mut dst = b.clone();
            let mut want = b.clone();
            smooth_row([&a, &b, &c], &mut dst, span.clone());
            for x in span {
                for k in 0..3 {
                    let mut sum = 0;
                    for line in [&a, &b, &c] {
                        for j in [x.saturating_sub(1), x, (x + 1).min(w - 1)] {
                            sum += line[j * 4 + k] as u32;
                        }
                    }
                    want[x * 4 + k] = (sum / 9) as u8;
                }
            }
            assert_eq!(dst, want);
        }
    }
}

#[test]
fn blocks_count_odd_widths_and_skip_the_end_of_each_line() {
    for w in [1, 2, 3, 6, 7, 8, 9, 32, 37, 63, 199, 200] {
        for h in [1, 3, 19, 200] {
            let pitch = 4 * w + 5;
            let n = (h - 1) * pitch + 4 * w;
            for pixels in [bytes(n, 4350), vec![255; n]] {
                for mode in [Weight::All, Weight::Alpha, Weight::Visible] {
                    let mut expected = [0u64; 4];
                    for line in pixels.chunks(pitch) {
                        for (a, b) in expected.iter_mut().zip(sum(&line[..4 * w], mode)) {
                            *a += b;
                        }
                    }
                    assert_eq!(cell_sum(&pixels, pitch, w, h, mode), expected, "크기 {w}×{h}");
                }
            }
        }
    }
}

#[test]
fn rounded_corners_keep_rgb_and_the_gap_in_the_middle() {
    for r in [1, 2, 7, 8, 13, 15, 16, 17, 32, 123, 511] {
        for w in [r * 2, r * 2 + 7] {
            let original = bytes(w * 8, 4351);
            for y in 0..r {
                let mut actual = original.clone();
                let (top, bottom) = actual.split_at_mut(w * 4);
                corner_rows(top, bottom, r, y);
                let mut expected = original.clone();
                for (i, p) in expected.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let x = (i % w) as f32 + 0.5;
                    let dx = x - x.clamp(r as f32, (w - r) as f32);
                    let dy = y as f32 + 0.5 - r as f32;
                    let cover = (r as f32 - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0., 1.);
                    p[3] = (p[3] as f32 * cover) as u8;
                }
                assert!(actual == expected, "너비 {w}, 반지름 {r}, 줄 {y}");
            }
        }
    }
}

#[test]
fn rgb24_keeps_color_order_and_row_edges() {
    let src = bytes(4096 + 32, 146);
    for pixels in (0..=151).chain([255, 256, 257, 1023, 1024]) {
        for bgra in [true, false] {
            let offset = pixels % 32;
            let row = &src[offset..][..pixels * 4];
            let mut buf = vec![127; pixels * 3 + 2];
            pack_rgb(row, &mut buf[1..][..pixels * 3], bgra);
            assert_eq!((buf[0], buf[buf.len() - 1]), (127, 127));
            for (p, d) in row.chunks_exact(4).zip(buf[1..].chunks_exact(3)) {
                assert_eq!(d, if bgra { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] });
            }
        }
    }
}

#[test]
fn same_bgra_matches_opaque_rgba_for_each_byte() {
    let mut bgra = bytes(1029, 334);
    assert!(!same_bgra(&bgra[..4], &bgra[..3]));
    assert!(!same_bgra(&bgra[..3], &bgra[..3]));
    for pixels in (0..=67).chain([127, 128, 129, 255, 256]) {
        let row = &mut bgra[3..][..pixels * 4];
        let mut rgba: Vec<_> = row.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
        assert!(same_bgra(row, &rgba));
        for i in 0..row.len() {
            row[i] ^= 1;
            assert_eq!(same_bgra(row, &rgba), i % 4 == 3);
            row[i] ^= 1;
            rgba[i] ^= 1;
            assert!(!same_bgra(row, &rgba));
            rgba[i] ^= 1;
        }
    }
}

#[test]
fn equal_checks_every_byte_and_length() {
    let a = bytes(193, 402);
    for len in 0..=a.len() {
        let mut b = a[..len].to_vec();
        assert_eq!(equal(&a, &b), len == a.len());
        assert!(equal(&a[..len], &b));
        for i in 0..len {
            b[i] ^= 1;
            assert!(!equal(&a[..len], &b));
            b[i] ^= 1;
        }
    }
}

#[test]
fn changed_counts_rgba_once_and_uses_strict_limits() {
    let a = bytes(2071, 1007);
    let b = bytes(2114, 3024);
    for offset in 0..32 {
        let (a, b) = (&a[offset..], &b[32 - offset..]);
        for t in [0u8, 1, 20, 30, 63, 127, 128, 200, 254, 255] {
            for sum in [2 * i32::from(t), 1020] {
                let n = a
                    .chunks_exact(4)
                    .zip(b.chunks_exact(4))
                    .filter(|(p, q)| {
                        let mut total = 0;
                        for i in 0..4 {
                            let delta = p[i].abs_diff(q[i]);
                            if delta > t {
                                return true;
                            }
                            total += i32::from(delta);
                        }
                        total > sum
                    })
                    .count();
                for limit in [0, 1, 8, 61, n.saturating_sub(1), n, usize::MAX] {
                    let found = changed_pixels(a, b, t, sum, limit);
                    if n > limit {
                        assert!(found > limit && found <= n);
                    } else {
                        assert_eq!(found, n);
                    }
                }
            }
        }
    }
    let mut b = [0; 36];
    b[..4].copy_from_slice(&[20, 20, 0, 0]);
    b[4..8].copy_from_slice(&[15, 16, 10, 0]);
    b[31] = 21;
    b[35] = 20;
    assert_eq!(changed_pixels(&[0; 36], &b, 20, 40, 10), 2);
}

#[test]
fn visible_span_handles_transparent_pixels_and_overlapping_reads() {
    for len in 0..69 {
        let mut row = [100, 200, 255, 0].repeat(len);
        assert_eq!(visible_span(&row), None);
        for x in 0..len {
            row[x * 4 + 3] = 1;
            for y in x..len {
                row[y * 4 + 3] = 255;
                assert_eq!(visible_span(&row), Some((x, y)));
                row[y * 4 + 3] = 0;
                row[x * 4 + 3] = 1;
            }
            row[x * 4 + 3] = 0;
        }
    }
}

#[test]
fn overlays_match_float_rounding_with_fades_clipping_and_incomplete_pixels() {
    let src = bytes(8192, 761);
    let base = bytes(8192, 304);
    for i in 0..32 {
        for size in [0, 3, 4, 7, 8, 15, 16, 17, 31, 32, 36, 97, 4099] {
            let s = &src[i..i + size + i % 3];
            let start = 31 - i;
            let end = start + size + (i + 1) % 3;
            for opacity in [0.0, 0.001, 0.1, 0.25, 0.5, 0.75, 0.997, 1.0] {
                let mut got = base[..end + 5].to_vec();
                let mut expected = got.clone();
                for (p, d) in s.as_chunks::<4>().0.iter().zip(expected[start..end].as_chunks_mut::<4>().0) {
                    let a = p[3] as f32 / 255.0;
                    let t = a * opacity;
                    for k in 0..3 {
                        d[k] = (p[k] as f32 * a * opacity + d[k] as f32 * (1. - t)).round() as u8;
                    }
                    d[3] = (t * 255. + d[3] as f32 * (1. - t)).round() as u8;
                }
                overlay(s, &mut got[start..end], opacity);
                assert_eq!(got, expected, "시작={i} 길이={size} 불투명도={opacity}");
            }
        }
    }
}

#[test]
fn mask_weights_keep_alpha_and_use_the_right_pixel() {
    for n in 0..69 {
        let src = bytes(4 * n, 41);
        let base = bytes(4 * n, 317);
        let weights: Vec<_> = (0..n).map(|i| [0., 1., 0.5, 0.125, 0.77, 0.003, 0.998][i % 7]).collect();
        for other in [Some(src.as_slice()), None] {
            let mut expected = base.clone();
            for (i, &t) in weights.iter().enumerate() {
                for k in i * 4..i * 4 + 3 {
                    let v = base[k] as f32;
                    expected[k] = if other.is_some() { v + (src[k] as f32 - v) * t } else { v * t }.round() as u8;
                }
            }
            let mut got = base.clone();
            mask_rgb(&mut got, other, &weights);
            assert_eq!(got, expected);
        }
    }
}

#[test]
fn outline_repeats_edge_pixels_and_preserves_alpha_at_the_threshold() {
    for w in 1..=39 {
        for h in [1, 2, 7, 13] {
            let base = bytes(w * h * 4, 927);
            let lum = luminance(&base);
            let at = |x: usize, y: usize| lum[y.min(h - 1) * w + x.min(w - 1)];
            let strength = |x: usize, y: usize| {
                let (l, u) = (x.saturating_sub(1), y.saturating_sub(1));
                let gx = at(x + 1, u) + 2. * at(x + 1, y) + at(x + 1, y + 1) - at(l, u) - 2. * at(l, y) - at(l, y + 1);
                let gy = at(l, y + 1) + 2. * at(x, y + 1) + at(x + 1, y + 1) - at(l, u) - 2. * at(x, u) - at(x + 1, u);
                (gx * gx + gy * gy).sqrt()
            };
            for limit in [0., 100., 255., strength(w / 2, h / 2)] {
                let mut expected = base.clone();
                for (i, p) in expected.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    if strength(i % w, i / w) > limit {
                        p[..3].fill(0);
                    }
                }
                let mut got = base.clone();
                outline(&lum, &mut got, w, h, limit);
                assert_eq!(got, expected, "{w}×{h} 기준값={limit}");
            }
        }
    }
}

#[test]
fn transformed_overlays_match_four_neighbors_even_across_blocks() {
    // 픽셀마다 네 이웃을 직접 찾아 계산한다. 가로 줄을 재사용하는 코드와 독립된 기준이다.
    for (sw, sh, fw, fh) in [(1, 1, 7, 8), (3, 5, 5, 7), (17, 13, 21, 27), (211, 75, 285, 101), (619, 5, 2051, 12)] {
        let src = bytes((sw * sh * 4) as usize, 12987);
        let base = bytes((fw * fh * 4) as usize, 4320);
        let read = |x: i32, y: i32| {
            let x = x.clamp(0, sw as i32 - 1) as u32;
            let y = y.clamp(0, sh as i32 - 1) as u32;
            let p = &src[((y * sw + x) * 4) as usize..];
            let a = p[3] as f32 / 255.;
            [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, a]
        };
        for scale in [0.21f32, 0.5, 0.9, 0.99999, 1., 1.00005, 1.01, 1.7, 2.0, 3.45] {
            for (cx, cy, opacity, angle) in [
                (fw as f32 / 2., fh as f32 / 2., 1., 0f32),
                (3.125, 5.713, 0.5, 0.),
                (-1., -0.1, 0.017, 0.),
                (fw as f32 + 1., fh as f32, 0.875, 0.),
                (fw as f32 / 2., fh as f32 / 2., 0.728, 0.17),
                (3.125, 5.713, 0.5, -0.85),
                (3.125, 5.713, 1., std::f32::consts::FRAC_PI_2),
                (fw as f32, fh as f32 / 3., 0.23, -2.81),
            ] {
                let mut expected = base.clone();
                let (sin, cos) = angle.sin_cos();
                for y in 0..fh {
                    for x in 0..fw {
                        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                        let sx = (cos * dx + sin * dy) / scale + sw as f32 / 2.;
                        let sy = (-sin * dx + cos * dy) / scale + sh as f32 / 2.;
                        if sx < 0. || sy < 0. || sx >= sw as f32 || sy >= sh as f32 {
                            continue;
                        }
                        let (ix, iy) = ((sx - 0.5).floor() as i32, (sy - 0.5).floor() as i32);
                        let (tx, ty) = (sx - 0.5 - ix as f32, sy - 0.5 - iy as f32);
                        let (a, b, c, d) = (read(ix, iy), read(ix + 1, iy), read(ix, iy + 1), read(ix + 1, iy + 1));
                        let p: [f32; 4] = std::array::from_fn(|k| {
                            if angle == 0. && (scale - 1.).abs() < 1e-4 {
                                return read(sx as i32, sy as i32)[k];
                            }
                            let top = a[k] + (b[k] - a[k]) * tx;
                            let bottom = c[k] + (d[k] - c[k]) * tx;
                            top + (bottom - top) * ty
                        });
                        let dst = &mut expected[((y * fw + x) * 4) as usize..];
                        let alpha = p[3] * opacity;
                        for k in 0..4 {
                            let v = if k == 3 { alpha * 255. } else { p[k] * opacity };
                            dst[k] = (v + dst[k] as f32 * (1. - alpha)).round() as u8;
                        }
                    }
                }
                let mut got = base.clone();
                if angle == 0. {
                    scale_overlay(&src, (sw, sh), &mut got, (fw, fh), (cx, cy), scale, opacity);
                } else {
                    rotate_overlay(&src, (sw, sh), &mut got, (fw, fh), (cx, cy), scale, angle, opacity);
                }
                let diff = got.iter().zip(&expected).position(|(a, b)| a != b);
                assert_eq!(diff, None, "{sw}×{sh} 위치=({cx},{cy}) 배율={scale} 각도={angle} 불투명도={opacity}");
            }
        }
    }
}

#[test]
fn overlay_rounds_every_foreground_background_alpha_combination() {
    // 한 색 채널의 모든 조합. 끝 한 픽셀은 어셈블리 빌드에서도 Rust가 처리한다.
    let mut src = vec![0; 257 * 4];
    let mut base = vec![0; src.len()];
    let mut expected = base.clone();
    for a in 0..=255u8 {
        let t = a as f32 / 255.0;
        for fg in 0..=255u8 {
            for i in 0..257 {
                let bg = i as u8;
                let p = 4 * i;
                src[p..p + 4].copy_from_slice(&[fg, fg, fg, a]);
                base[p..p + 4].fill(bg);
                let value = (fg as f32 * t + bg as f32 * (1.0 - t)).round() as u8;
                let alpha = (t * 255.0 + bg as f32 * (1.0 - t)).round() as u8;
                expected[p..p + 4].copy_from_slice(&[value, value, value, alpha]);
            }
            overlay(&src, &mut base, 1.0);
            assert_eq!(base, expected, "앞색={fg} 알파={a}");
        }
    }
}

#[test]
fn blend_matches_integer_division_and_preserves_padding() {
    let bg = [0u8, 128, 255];
    for offset in 0..32 {
        for count in [0, 1, 3, 4, 5, 7, 8, 15, 16, 21, 255, 256, 1025] {
            let src = bytes(offset + count * 4 + 1, (offset + 211) as u32);
            let row = &src[offset..];
            let sentinel = bytes(offset + row.len() + 5, 581);
            let mut dst = sentinel.clone();
            let mut expected = sentinel.clone();
            let end = offset + row.len();
            for (p, q) in row.chunks_exact(4).zip(expected[offset..end].chunks_exact_mut(4)) {
                let a = u32::from(p[3]);
                for k in 0..3 {
                    q[k] = ((p[k] as u32 * a + q[k] as u32 * (255 - a)) / 255) as u8;
                }
                q[3] = (a + q[3] as u32 * (255 - a) / 255) as u8;
            }
            over(row, &mut dst[offset..end]);
            assert_eq!(dst, expected);
            let mut v = row.to_vec();
            let mut w = row.to_vec();
            flatten(&mut v, bg);
            premultiply(&mut w);
            let rgb = rgb_on_white(row);
            assert_eq!(rgb.len(), count * 3);
            for (i, p) in row.chunks_exact(4).enumerate() {
                let a = p[3] as u32;
                for k in 0..3 {
                    let c = u32::from(p[k]);
                    assert_eq!(w[i * 4 + k], ((c * a + 127) / 255) as u8);
                    assert_eq!(v[i * 4 + k], ((c * a + bg[k] as u32 * (255 - a)) / 255) as u8);
                    assert_eq!(rgb[i * 3 + k], ((c * a + 255 * (255 - a)) / 255) as u8);
                }
                assert_eq!(v[i * 4 + 3], 255);
                assert_eq!(w[i * 4 + 3], p[3]);
            }
            assert_eq!(v.last(), row.last());
            assert_eq!(w.last(), row.last());
            assert!(!has_alpha(&v));
            assert_eq!(has_alpha(row), row.chunks_exact(4).any(|p| p[3] != 255));
        }
    }
}

#[test]
fn every_alpha_and_channel_value() {
    let mut p = Vec::with_capacity(256 * 256 * 4);
    for a in 0..=255u8 {
        for c in 0..=255u8 {
            p.extend_from_slice(&[c, 255 - c, a, a]);
        }
    }
    let mut q = p.clone();
    let mut premul = p.clone();
    flatten(&mut q, [255, 0, 17]);
    premultiply(&mut premul);
    let rgb = rgb_on_white(&p);
    for i in 0..256 * 256 {
        let a = i / 256;
        let c = i % 256;
        assert_eq!(q[4 * i], ((c * a + 255 * (255 - a)) / 255) as u8);
        assert_eq!(q[4 * i + 1], ((255 - c) * a / 255) as u8);
        assert_eq!(q[4 * i + 2], ((a * a + 17 * (255 - a)) / 255) as u8);
        assert_eq!(rgb[3 * i], q[4 * i]);
        assert_eq!(premul[4 * i], ((c * a + 127) / 255) as u8);
        assert_eq!(premul[4 * i + 3], a as u8);
    }
}

#[test]
fn color_table_and_fill_match_each_channel() {
    let lut: [[u8; 256]; 3] = std::array::from_fn(|k| std::array::from_fn(|c| (c * (41 + k) + 71 * k) as u8));
    for len in [0, 3, 12, 31, 32, 33, 100, 4095, 4096, 4097, 65567] {
        let src = bytes(len, 48329);
        let mut dst = src.clone();
        table(&mut dst, &lut);
        for (p, q) in src.chunks_exact(4).zip(dst.chunks_exact(4)) {
            assert_eq!(q, [lut[0][p[0] as usize], lut[1][p[1] as usize], lut[2][p[2] as usize], p[3]]);
        }
        fill(&mut dst, [255, 83, 9, 203]);
        invert(&mut dst);
        for q in dst.chunks_exact(4) {
            assert_eq!(q, [0, 172, 246, 203]);
        }
        assert_eq!(&dst[len / 4 * 4..], &src[len / 4 * 4..]);
    }
}

#[test]
fn luma_matches_f32_order_threshold_and_rounding() {
    let mut src = bytes(8195 * 4, 8805021);
    for c in 0..=255u8 {
        src.extend_from_slice(&[c, c, c, c]);
    }
    let lum: Vec<f32> =
        src.chunks_exact(4).map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).collect();
    assert_eq!(luminance(&src), lum);
    for t in [None, Some(0.), Some(127.5), Some(255.), Some(lum[42])] {
        let mut dst = src.clone();
        grayscale(&mut dst, t);
        for ((p, q), &y) in src.chunks_exact(4).zip(dst.chunks_exact(4)).zip(&lum) {
            let v = match t {
                Some(th) => (y > th) as u8 * 255,
                None => y.round() as u8,
            };
            assert_eq!(q, [v, v, v, p[3]]);
        }
    }
}

#[test]
fn float_stereo_rounds_halves_clips_and_keeps_pairs() {
    let mut data = vec![42u8];
    for v in [-0., 0., -1., 1., -2., 2., f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.005, 0.25, -0.25] {
        data.extend(v.to_le_bytes());
    }
    for i in -32767..32767 {
        let v = (i as f32 + 0.5) / 32767.;
        for sample in [v.next_down(), v, v.next_up()] {
            data.extend(sample.to_le_bytes());
        }
    }
    data.extend(bytes(8192, 42));
    for len in (0..=95).chain([data.len() - 1]) {
        let mut out = vec![1, 2, 3];
        let mut expected = out.clone();
        let input = &data[1..1 + len];
        for s in input[..len / 8 * 8].chunks_exact(4) {
            let v = f32::from_le_bytes(s.try_into().unwrap());
            expected.extend(((v.clamp(-1., 1.) * 32767.).round() as i16).to_le_bytes());
        }
        stereo16(input, &mut out);
        assert_eq!(out.len(), expected.len());
        assert_eq!(out.iter().zip(&expected).position(|(a, b)| a != b), None);
    }
}

#[test]
fn convolution_follows_input_order_and_ignores_zero_weights_rows() {
    for width in [0, 4, 7, 9, 16, 32, 64] {
        for channels in [0, 1, 5, 32, 64] {
            let input: Vec<_> = bytes(channels, 123)
                .iter()
                .enumerate()
                .map(|(i, &v)| match i % 6 {
                    1 => -0.,
                    3 => 0.,
                    _ => v as f32 / 91. - 1.2,
                })
                .collect();
            let mut weights: Vec<_> =
                bytes(1 + width * channels, 53).into_iter().map(|v| v as f32 / 255. - 0.5).collect();
            let mut got = vec![0.99; width + 2];
            let mut want = got.clone();
            for (i, &v) in input.iter().enumerate() {
                for j in 0..width {
                    let w = &mut weights[1 + i * width + j];
                    if v != 0. {
                        want[j + 1] += v * *w;
                    } else {
                        *w = f32::NAN;
                    }
                }
            }
            accumulate(&mut got[1..1 + width], &input, &weights[1..]);
            assert_eq!(got, want, "{width} / {channels}");
        }
    }
}

#[test]
fn mixes_keep_the_same_alpha_and_rounding_as_the_filters() {
    let input = bytes(65537, 7);
    let other = bytes(65536, 12345);
    for len in [0, 4, 8, 13, 259, 65536] {
        let data = &input[1..1 + len];
        let q = &other[..len];
        for t in [-2., -0.9, 0., 0.07, 0.3, 0.5, 0.7, 1., f32::NAN] {
            for mode in [
                Mix::Rgb(q),
                Mix::Rgba(q),
                Mix::Trail(q),
                Mix::Fade(0),
                Mix::Fade(255),
                Mix::Bloom(q, false),
                Mix::Bloom(q, true),
            ] {
                let mut got = data.to_vec();
                mix(&mut got, mode, t);
                for i in 0..len {
                    if i % 4 == 3 && !matches!(mode, Mix::Trail(_) | Mix::Rgba(_)) {
                        assert_eq!(got[i], data[i]);
                        continue;
                    }
                    let (a, b) = (data[i] as f32, q[i] as f32);
                    let expected = match mode {
                        Mix::Fade(color) => a + (color as f32 - a) * t,
                        Mix::Rgb(_) if t < 0. => a + (a - b) * -t,
                        Mix::Rgb(_) | Mix::Rgba(_) => a + (b - a) * t,
                        Mix::Trail(_) => a * (1. - t) + b * t,
                        Mix::Bloom(_, true) => (1. - (1. - a / 255.) * (1. - b / 255. * t)) * 255.,
                        Mix::Bloom(_, false) => (a / 255. + (b / 255. - a / 255.) * t * 0.7) * 255.,
                    };
                    assert_eq!(got[i], expected.round().clamp(0., 255.) as u8, "i={i}, t={t}");
                }
            }
        }
    }
}

#[test]
fn tiles_flip_both_axes_with_non_square_and_short_edges() {
    for w in [0, 1, 3, 7, 8, 9, 15, 16, 17, 31, 40, 257] {
        for h in [0, 1, 5, 8, 9, 13, 16, 17, 25] {
            let n = w * h * 4;
            let input = bytes(n + 1, 899);
            let src = &input[1..];
            let mut got = vec![42; n + 5];
            reverse(src, &mut got[2..2 + n]);
            assert!(src.chunks_exact(4).rev().eq(got[2..2 + n].chunks_exact(4)));
            for flip_y in [true, false] {
                for flip_x in [true, false] {
                    transpose(src, &mut got[2..2 + n], w, h, flip_y, flip_x);
                    assert_eq!(&got[..2], &[42; 2]);
                    assert_eq!(&got[2 + n..], &[42; 3]);
                    for y in 0..h {
                        for x in 0..w {
                            let nx = if flip_y { h - 1 - y } else { y };
                            let ny = if flip_x { w - 1 - x } else { x };
                            let i = (y * w + x) * 4;
                            let j = (ny * h + nx) * 4 + 2;
                            assert_eq!(&got[j..j + 4], &src[i..i + 4], "{w}x{h}, {x},{y}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn median_matches_sort_including_clamped_edges_and_alpha() {
    for w in [0, 1, 2, 3, 8, 9, 10, 11, 16, 18, 19, 1921] {
        for h in [0, 1, 2, 4, 9] {
            let input = bytes(w * h * 4 + 1, 111);
            let src = &input[1..];
            let mut dst = vec![0; src.len() + 6];
            median(src, &mut dst[3..3 + src.len()], w, h);
            for i in 0..src.len() {
                let (x, y, c) = (i / 4 % w, i / 4 / w, i % 4);
                let mut v = [0u8; 9];
                for (k, b) in v.iter_mut().enumerate() {
                    let xx = (x + k % 3).saturating_sub(1).min(w - 1);
                    let yy = (y + k / 3).saturating_sub(1).min(h - 1);
                    *b = src[(yy * w + xx) * 4 + c];
                }
                v.sort();
                assert_eq!(dst[3 + i], if c == 3 { src[i] } else { v[4] }, "{w}x{h} at {i}");
            }
            assert_eq!(dst[..3], [0; 3]);
            assert_eq!(dst[3 + src.len()..], [0; 3]);
        }
    }
}

#[test]
fn unpremultiply_keeps_zero_alpha_and_clips_the_quotient() {
    let mut px: Vec<u8> = (0..65536).flat_map(|i| [i as u8, !i as u8, (i / 319) as u8, (i / 256) as u8]).collect();
    px.extend([1, 2, 3, 5, 6]);
    let mut expected = px.clone();
    for p in expected.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    unpremultiply(&mut px);
    assert_eq!(px.iter().zip(expected).position(|(&x, y)| x != y), None);
}

#[test]
fn blur_matches_the_clamped_average_with_and_without_tiles() {
    for (w, h) in [(0, 0), (1, 5), (7, 9), (8, 8), (9, 11), (16, 17), (18, 15), (47, 25)] {
        for (r, passes) in [(0, 1), (1, 0), (1, 1), (2, 3), (7, 1), (12, 1), (100, 1), (128, 1), (129, 1)] {
            let mut expected = bytes(w * h * 4, 991);
            let mut got = expected.clone();
            blur(&mut got, w, h, r, passes);
            for _ in 0..passes {
                for horizontal in [true, false] {
                    let input = expected.clone();
                    for (i, out) in expected.iter_mut().enumerate() {
                        let (x, y) = (i / 4 % w, i / 4 / w);
                        let mut sum = 0;
                        for offset in 0..=r * 2 {
                            let sx = if horizontal { (x + offset).saturating_sub(r).min(w - 1) } else { x };
                            let sy = if horizontal { y } else { (y + offset).saturating_sub(r).min(h - 1) };
                            sum += input[(sy * w + sx) * 4 + i % 4] as usize;
                        }
                        *out = (sum / (2 * r + 1)) as u8;
                    }
                }
            }
            assert_eq!(got.iter().zip(expected).position(|(&a, b)| a != b), None, "{w}x{h}, r={r}, passes={passes}");
        }
    }
    for r in 1..=128 {
        let mut flat = vec![255; 9 * 9 * 4];
        blur(&mut flat, 9, 9, r, 1);
        assert!(flat.iter().all(|&v| v == 255));
    }
}

#[test]
fn weighted_sums_keep_the_four_channels_separate() {
    let all = bytes(2 * 65536 * 4 + 69, 55981);
    for len in [0, 7, 8, 13, 24, 256, 65536 * 4 - 1, 65536 * 4, all.len() - 1] {
        for input in [&all[1..1 + len], &vec![255; len]] {
            for mode in [Weight::All, Weight::Alpha, Weight::Visible] {
                let mut expected = [0u64; 4];
                for p in input.chunks_exact(4) {
                    let w = match mode {
                        Weight::Alpha => p[3] as u64,
                        Weight::Visible if p[3] == 0 => 0,
                        _ => 1,
                    };
                    for i in 0..3 {
                        expected[i] += p[i] as u64 * w;
                    }
                    expected[3] += w;
                }
                assert_eq!(sum(input, mode), expected);
            }
        }
    }
}

#[test]
fn chroma_includes_the_boundary_and_keeps_removed_colors() {
    let data = bytes(2061, 8499);
    for key in [[0; 3], [255; 3], [0, 255, 0], [18, 58, 144]] {
        for color in [None, Some([0; 3]), Some([255, 14, 235])] {
            let distance = |p: &[u8]| (0..3).map(|c| (p[c] as f32 - key[c] as f32).powi(2)).sum::<f32>().sqrt();
            let r = distance(&data[12..16]);
            for radius in [1., 48., 250., 442., r.next_down(), r, r.next_up(), f32::NAN] {
                let mut want = data.clone();
                let mut got = data.clone();
                for p in want.chunks_exact_mut(4) {
                    if distance(p) <= radius {
                        if let Some([r, g, b]) = color {
                            p.copy_from_slice(&[r, g, b, 255]);
                        } else {
                            p[3] = 0;
                        }
                    }
                }
                chroma(&mut got, key, radius, color);
                assert_eq!(got.iter().zip(&want).position(|(a, b)| a != b), None);
            }
        }
    }
}

#[test]
fn hdr_lut_accepts_all_half_bits_and_honors_short_destinations() {
    let lut: Box<[u8; 65536]> = bytes(65536, 200).into_boxed_slice().try_into().unwrap();
    let mut src = vec![42];
    for i in 0..=u16::MAX {
        for v in [i, !i, i.swap_bytes(), 5] {
            src.extend_from_slice(&v.to_le_bytes());
        }
    }
    for n in (0..=65).chain([65536 * 8]) {
        for m in [n / 2, n / 2 + 7, n / 3] {
            let mut dst = vec![7; m + 1];
            hdr(&src[1..1 + n], &mut dst[1..], &lut);
            let used = (m / 4).min(n / 8);
            for i in 0..used {
                let j = i * 4 + 1;
                assert_eq!(&dst[j..j + 4], [lut[i], lut[65535 - i], lut[(i as u16).swap_bytes() as usize], 255]);
            }
            assert_eq!(dst[0], 7);
            assert!(dst[used * 4 + 1..].iter().all(|&v| v == 7));
        }
    }
}

#[test]
fn tone_filters_match_one_pixel_at_a_time_without_changing_alpha() {
    let input = bytes(20003, 118);
    for mode in [
        Tone::Saturation(0.),
        Tone::Saturation(0.275),
        Tone::Saturation(1.),
        Tone::Saturation(1.99),
        Tone::Saturation(2.),
        Tone::Sepia(0.),
        Tone::Sepia(0.137),
        Tone::Sepia(0.5),
        Tone::Sepia(1.),
        Tone::Duo([0; 3], [200, 110, 30]),
        Tone::Duo([218, 17, 145], [0, 210, 22]),
    ] {
        let mut expected = input.clone();
        for p in expected.chunks_exact_mut(4) {
            let alpha = p[3];
            // 한 픽셀만 주면 같은 옵션으로 Rust 계산만 실행된다.
            tone(p, mode);
            assert_eq!(p[3], alpha);
        }
        let mut got = input.clone();
        tone(&mut got, mode);
        assert_eq!(got.iter().zip(expected).position(|(&a, b)| a != b), None);
    }
}

#[test]
fn gif_updates_only_new_opaque_colors_and_expands_to_clear_the_next_frame() {
    let frame = bytes(1056, 1019);
    let next = bytes(1056, 205);
    for len in (0..=89).chain([127, 1024, 1052]) {
        for tol in [0, 1, 30, 127, 128, 254, 255] {
            let mut sent = vec![0; len];
            let mut reference: Vec<Option<[u8; 3]>> = vec![None; len / 4];
            for round in 0..5 {
                let mut px = frame[round..round + len].to_vec();
                if round == 2 {
                    px = frame[1..1 + len].to_vec();
                }
                for (i, p) in px.chunks_exact_mut(4).enumerate() {
                    p[3] = [0, 127, 128, 192, 255][i % 5];
                }
                let mut expected = px.clone();
                for (p, s) in expected.chunks_exact_mut(4).zip(&mut reference) {
                    let changed = p[3] >= 128 && s.is_none_or(|rgb| (0..3).any(|k| p[k].abs_diff(rgb[k]) > tol));
                    if changed {
                        *s = Some([p[0], p[1], p[2]]);
                    }
                    p[3] = if changed { 255 } else { 0 };
                }
                let q = &next[round..round + len];
                let mut last = px.clone();
                let mut prev = sent.clone();
                let last_span = gif_update(&mut last, &mut prev, tol, None);
                let got_span = gif_update(&mut px, &mut sent, tol, Some(q));
                assert_eq!(px, expected);
                assert_eq!(last, expected);
                assert_eq!(sent, prev);
                assert_eq!(last_span, visible_span(&expected).map(|(a, b)| (a, b, false)));
                for (s, orig) in sent.chunks_exact(4).zip(&reference) {
                    let color = (s[3] != 0).then_some([s[0], s[1], s[2]]);
                    assert_eq!(color, *orig);
                }
                let to_clear: Vec<_> = (0..len / 4).filter(|&i| reference[i].is_some() && q[i * 4 + 3] < 128).collect();
                let bounds = to_clear.first().copied().zip(to_clear.last().copied());
                assert_eq!(disposal_span(&sent, q), bounds);
                let touched = (0..len / 4).filter(|&i| expected[i * 4 + 3] == 255 || to_clear.contains(&i));
                let want = touched.clone().next().zip(touched.last()).map(|(a, b)| (a, b, bounds.is_some()));
                assert_eq!(got_span, want);
                if let Some((x0, x1)) = bounds {
                    sent[x0 * 4..(x1 + 1) * 4].fill(0);
                    reference[x0..=x1].fill(None);
                }
            }
        }
    }
    let sent = [0, 0, 0, 255].repeat(41);
    let mut next = [0, 0, 0, 128].repeat(41);
    assert_eq!(disposal_span(&sent, &next), None);
    for pos in 0..41 {
        next[pos * 4 + 3] = 127;
        assert_eq!(disposal_span(&sent, &next), Some((pos, pos)));
        let mut same = sent.clone();
        assert_eq!(gif_update(&mut same, &mut sent.clone(), 0, Some(&next)), Some((pos, pos, true)));
        next[pos * 4 + 3] = 128;
    }
}

#[test]
fn palette_matches_original_walk_order_for_ties_and_partial_blocks() {
    let random = bytes(1024, 372);
    for n in [0, 1, 6, 7, 8, 9, 13, 16, 17, 31, 32, 63, 129, 244, 249, 255, 256] {
        let mut colors: Vec<_> =
            random.chunks_exact(4).take(n).enumerate().map(|(j, x)| [x[0], x[1], x[2], j as u8]).collect();
        if n >= 8 {
            colors[0] = [11, 140, 80, 0];
            colors[1] = [9, 140, 80, 1];
            colors[2] = [12, 139, 80, 2];
            colors[3] = [9, 140, 80, 3];
        }
        let palette = Palette::new(colors.iter().copied());
        let mut prepared = Palette::new(colors.iter().copied());
        prepared.prepare(4096);
        colors.sort_unstable_by_key(|&[r, g, b, j]| (g, r, b, j));
        for [r, g, b] in [[10, 140, 80], [9, 140, 80], [0, 0, 0], [255, 255, 255]]
            .into_iter()
            .chain(random.windows(3).map(|v| [v[0], v[1], v[2]]))
        {
            let start = colors.partition_point(|p| p[1] < g);
            let order = (0..n).flat_map(|i| [Some(start + i), start.checked_sub(i + 1)]);
            let want = order
                .flatten()
                .filter_map(|i| colors.get(i))
                .min_by_key(|c| {
                    (i32::from(c[0]) - r as i32).pow(2)
                        + (i32::from(c[1]) - g as i32).pow(2)
                        + (i32::from(c[2]) - b as i32).pow(2)
                })
                .map_or(0, |p| p[3]);
            assert_eq!(palette.nearest(r, g, b), want, "{n}색 {r}/{g}/{b}");
            assert_eq!(prepared.nearest(r, g, b), want, "계산표 {n}색 {r}/{g}/{b}");
        }
    }
    // 정렬 순서의 양 끝에서도 마지막 9비트 순번을 정확히 읽어야 한다.
    let mut full = Palette::new((0..=255).map(|v| [v, 127, v, v]));
    full.prepare(65536);
    assert_eq!(full.nearest(255, 0, 255), 255);
    assert_eq!(full.nearest(0, 255, 0), 0);
}

#[test]
fn portrait_capture_reads_only_the_cropped_rows_in_both_color_formats() {
    let table: Box<[u8; 65536]> = bytes(65536, 81).into_boxed_slice().try_into().unwrap();
    for quarter in 1..=3 {
        for lut in [None, Some(&*table)] {
            let bpp = if lut.is_some() { 8 } else { 4 };
            for w in [1, 7, 8, 9, 16, 17, 31, 62, 79] {
                for h in [1, 7, 8, 9, 17, 63, 64, 65, 71, 72, 128, 137] {
                    let (sw, sh) = if quarter == 2 { (w, h) } else { (h, w) };
                    let (pitch, stride) = (sw * bpp + 7, w * 4 + 19);
                    let input = bytes(3 + (sh - 1) * pitch + sw * bpp, (w * 1049 + h) as u32);
                    let mut want = vec![0x31; 13 + (h - 1) * stride + w * 4];
                    let mut got = want.clone();
                    // 기준은 반대로 입력의 각 픽셀이 출력 어디로 가는지를 따라간다.
                    for y in 0..sh {
                        for x in 0..sw {
                            let (dx, dy) = match quarter {
                                1 => (w - 1 - y, x),
                                2 => (w - 1 - x, h - 1 - y),
                                _ => (y, h - 1 - x),
                            };
                            let s = &input[3 + y * pitch + x * bpp..][..bpp];
                            let d = &mut want[13 + dy * stride + dx * 4..][..4];
                            d[3] = 255;
                            if let Some(t) = lut {
                                for (out, pair) in d[..3].iter_mut().zip(s.chunks_exact(2)) {
                                    *out = t[pair[0] as usize + 256 * pair[1] as usize];
                                }
                            } else {
                                d[..3].copy_from_slice(&[s[2], s[1], s[0]]);
                            }
                        }
                    }
                    assert!(rotated_screen(&input[3..], pitch, &mut got[13..], stride, (w, h), quarter, lut));
                    assert_eq!(want, got, "{quarter}회 회전, {w}×{h}, 픽셀당 {bpp}바이트");
                }
            }
        }
    }
}

#[test]
fn rotated_capture_rejects_short_rows_before_any_write() {
    let src = [1u8; 16 * 8 * 4];
    let mut dst = [0u8; 16 * 8 * 4];
    assert!(!rotated_screen(&src[1..], 64, &mut dst, 32, (8, 16), 1, None));
    assert!(!rotated_screen(&src, 64, &mut dst[1..], 32, (8, 16), 3, None));
    assert!(!rotated_screen(&src, 63, &mut dst, 32, (8, 16), 1, None));
    assert!(!rotated_screen(&src, 32, &mut dst, 31, (8, 16), 2, None));
    assert!(!rotated_screen(&src, usize::MAX, &mut dst, 32, (8, 16), 1, None));
    assert!(!rotated_screen(&src, 64, &mut dst, 32, (8, usize::MAX), 1, None));
    assert!(!rotated_screen(&src, 64, &mut dst, 32, (8, 16), 0, None));
    assert_eq!(dst, [0; 16 * 8 * 4]);
}
