//! Numeric operations from native264/grid264/src/guest/math.rs, shared semantics for primitive values.
use super::{
    Res,
    Value::{self as Word, *},
    class::Member,
};

pub(super) fn unary(op: u8, a: Word) -> Res<Word> {
    Ok(match (op, a) {
        (116, I(i)) => I(i.wrapping_neg()),
        (117, J(j)) => J(j.wrapping_neg()),
        (118, F(f)) => F(-f),
        (119, D(d)) => D(-d),
        (133, I(i)) => J(i.into()),
        (134, I(i)) => F(i as f32),
        (135, I(i)) => D(i.into()),
        (136, J(j)) => I(j as i32),
        (137, J(j)) => F(j as f32),
        (138, J(j)) => D(j as f64),
        (139, F(f)) => I(f as i32),
        (140, F(f)) => J(f as i64),
        (141, F(f)) => D(f.into()),
        (142, D(d)) => I(d as i32),
        (143, D(d)) => J(d as i64),
        (144, D(d)) => F(d as f32),
        (145, I(i)) => I(i as i8 as i32),
        (146, I(i)) => I(i as u16 as i32),
        (147, I(i)) => I(i as i16 as i32),
        _ => return Err("unary operand type".into()),
    })
}
fn compare<T: PartialOrd>(a: T, b: T, op: u8) -> Word {
    use std::cmp::Ordering::*;
    I(match a.partial_cmp(&b) {
        Some(Less) => -1,
        Some(Equal) => 0,
        Some(Greater) => 1,
        None if op == 149 || op == 151 => -1,
        None => 1,
    })
}
pub(super) fn binary(op: u8, a: Word, b: Word) -> Res<Word> {
    Ok(match (op, a, b) {
        (96, I(a), I(b)) => I(a.wrapping_add(b)),
        (97, J(a), J(b)) => J(a.wrapping_add(b)),
        (98, F(a), F(b)) => F(a + b),
        (99, D(a), D(b)) => D(a + b),
        (100, I(a), I(b)) => I(a.wrapping_sub(b)),
        (101, J(a), J(b)) => J(a.wrapping_sub(b)),
        (102, F(a), F(b)) => F(a - b),
        (103, D(a), D(b)) => D(a - b),
        (104, I(a), I(b)) => I(a.wrapping_mul(b)),
        (105, J(a), J(b)) => J(a.wrapping_mul(b)),
        (106, F(a), F(b)) => F(a * b),
        (107, D(a), D(b)) => D(a * b),
        (108 | 112, I(_), I(0)) | (109 | 113, J(_), J(0)) => {
            return Err("integer division by zero".into());
        }
        (108, I(a), I(b)) => I(a.wrapping_div(b)),
        (109, J(a), J(b)) => J(a.wrapping_div(b)),
        (110, F(a), F(b)) => F(a / b),
        (111, D(a), D(b)) => D(a / b),
        (112, I(a), I(b)) => I(a.wrapping_rem(b)),
        (113, J(a), J(b)) => J(a.wrapping_rem(b)),
        (114, F(a), F(b)) => F(a % b),
        (115, D(a), D(b)) => D(a % b),
        (120, I(a), I(b)) => I(a.wrapping_shl(b as u32)),
        (121, J(a), I(b)) => J(a.wrapping_shl(b as u32)),
        (122, I(a), I(b)) => I(a.wrapping_shr(b as u32)),
        (123, J(a), I(b)) => J(a.wrapping_shr(b as u32)),
        (124, I(a), I(b)) => I((a as u32).wrapping_shr(b as u32) as i32),
        (125, J(a), I(b)) => J((a as u64).wrapping_shr(b as u32) as i64),
        (126, I(a), I(b)) => I(a & b),
        (127, J(a), J(b)) => J(a & b),
        (128, I(a), I(b)) => I(a | b),
        (129, J(a), J(b)) => J(a | b),
        (130, I(a), I(b)) => I(a ^ b),
        (131, J(a), J(b)) => J(a ^ b),
        (148, J(a), J(b)) => compare(a, b, op),
        (149 | 150, F(a), F(b)) => compare(a, b, op),
        (151 | 152, D(a), D(b)) => compare(a, b, op),
        _ => return Err("binary operand type".into()),
    })
}
fn rounded(x: f64) -> f64 {
    let base = x.floor();
    if x - base >= 0.5 { base + 1.0 } else { base }
}
fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || a < b || (a == 0.0 && b == 0.0 && a.is_sign_negative()) {
        a
    } else {
        b
    }
}
fn max(a: f64, b: f64) -> f64 {
    -min(-a, -b)
}
fn sign(x: f64) -> f64 {
    if x == 0.0 || x.is_nan() {
        x
    } else {
        x.signum()
    }
}
fn finite(x: f64) -> Res<f64> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err("nonfinite coordinate".into())
    }
}
fn floor(x: f64) -> Res<i32> {
    let i = finite(x)? as i32;
    Ok(if x < (i as f64) { i.wrapping_sub(1) } else { i })
}

/// Older float-argument Mth uses a 16-bit phase and truncates after scaling.
/// Compute only the requested sample; the host's newer Mth rounds instead.
fn phase_sample(input: f32, offset: f32) -> f32 {
    let k = ((input * 10430.378_f32 + offset) as i32 & 65535) as f64;
    (k * std::f64::consts::TAU / 65536.).sin() as f32
}
fn wrap(x: f64) -> f64 {
    let v = x % 360.;
    if v >= 180. {
        v - 360.
    } else if v < -180. {
        v + 360.
    } else {
        v
    }
}
fn ordered(lo: f64, hi: f64) -> bool {
    lo < hi || (lo == hi && !(lo == 0. && lo.is_sign_positive() && hi.is_sign_negative()))
}
fn floor_div(a: i32, b: i32) -> i32 {
    let d = a.wrapping_div(b);
    if (a ^ b) < 0 && a.wrapping_rem(b) != 0 {
        d - 1
    } else {
        d
    }
}
fn ulp(x: f32) -> f32 {
    if x.is_nan() {
        x
    } else if x.is_infinite() {
        f32::INFINITY
    } else if x.abs() == f32::MAX {
        x.abs() - x.abs().next_down()
    } else {
        x.abs().next_up() - x.abs()
    }
}
/// Only explicit scalar operations. No method is resolved through a host loader.
pub(super) fn external(m: Member<'_>, args: &[Word]) -> Res<Word> {
    let bad = || format!("unsupported static call {}.{}{}", m.owner, m.name, m.desc);
    let key = (m.name, m.desc, args);
    Ok(match m.owner {
        "java/lang/Double" => match key {
            ("isFinite", "(D)Z", [D(v)]) => I(v.is_finite() as i32),
            ("isNaN", "(D)Z", [D(v)]) => I(v.is_nan() as i32),
            ("isInfinite", "(D)Z", [D(v)]) => I(v.is_infinite() as i32),
            ("doubleToLongBits", "(D)J", [D(v)]) => J(if v.is_nan() {
                0x7ff8_0000_0000_0000
            } else {
                v.to_bits() as i64
            }),
            ("doubleToRawLongBits", "(D)J", [D(v)]) => J(v.to_bits() as i64),
            ("longBitsToDouble", "(J)D", [J(v)]) => D(f64::from_bits(*v as u64)),
            _ => return Err(bad()),
        },
        "java/lang/Float" => match key {
            ("isFinite", "(F)Z", [F(v)]) => I(v.is_finite() as i32),
            ("isNaN", "(F)Z", [F(v)]) => I(v.is_nan() as i32),
            ("isInfinite", "(F)Z", [F(v)]) => I(v.is_infinite() as i32),
            ("floatToIntBits", "(F)I", [F(v)]) => I(if v.is_nan() {
                0x7fc0_0000
            } else {
                v.to_bits() as i32
            }),
            ("floatToRawIntBits", "(F)I", [F(v)]) => I(v.to_bits() as i32),
            ("intBitsToFloat", "(I)F", [I(v)]) => F(f32::from_bits(*v as u32)),
            _ => return Err(bad()),
        },
        "java/lang/Integer" => match key {
            ("numberOfLeadingZeros", "(I)I", [I(x)]) => I(x.leading_zeros() as i32),
            ("numberOfTrailingZeros", "(I)I", [I(x)]) => I(x.trailing_zeros() as i32),
            ("bitCount", "(I)I", [I(x)]) => I(x.count_ones() as i32),
            ("rotateLeft", "(II)I", [I(x), I(b)]) => I(x.rotate_left(*b as u32)),
            ("rotateRight", "(II)I", [I(x), I(b)]) => I(x.rotate_right(*b as u32)),
            ("reverseBytes", "(I)I", [I(x)]) => I(x.swap_bytes()),
            ("toUnsignedLong", "(I)J", [I(x)]) => J(*x as u32 as i64),
            ("highestOneBit", "(I)I", [I(x)]) => I(if *x == 0 {
                0
            } else {
                1_i32 << (31 - x.leading_zeros())
            }),
            ("lowestOneBit", "(I)I", [I(x)]) => I(*x & x.wrapping_neg()),
            ("signum", "(I)I", [I(x)]) => I(x.signum()),
            ("min", "(II)I", [I(x), I(y)]) => I((*x).min(*y)),
            ("max", "(II)I", [I(x), I(y)]) => I((*x).max(*y)),
            ("compare", "(II)I", [I(x), I(y)]) => I(x.cmp(y) as i32),
            _ => return Err(bad()),
        },
        "java/lang/Long" => match key {
            ("numberOfLeadingZeros", "(J)I", [J(x)]) => I(x.leading_zeros() as i32),
            ("numberOfTrailingZeros", "(J)I", [J(x)]) => I(x.trailing_zeros() as i32),
            ("bitCount", "(J)I", [J(x)]) => I(x.count_ones() as i32),
            ("rotateLeft", "(JI)J", [J(x), I(b)]) => J(x.rotate_left(*b as u32)),
            ("rotateRight", "(JI)J", [J(x), I(b)]) => J(x.rotate_right(*b as u32)),
            ("compare", "(JJ)I", [J(x), J(y)]) => I(x.cmp(y) as i32),
            ("signum", "(J)I", [J(x)]) => I(x.signum() as i32),
            _ => return Err(bad()),
        },
        "net/minecraft/util/Mth" => match key {
            ("sin", "(F)F", [F(x)]) if x.is_finite() => F(phase_sample(*x, 0.)),
            ("cos", "(F)F", [F(x)]) if x.is_finite() => F(phase_sample(*x, 16384.)),
            ("wrapDegrees", "(F)F", [F(x)]) => F(wrap((*x).into()) as f32),
            ("wrapDegrees", "(D)D", [D(x)]) => D(wrap(*x)),
            ("degreesDifference", "(FF)F", [F(x), F(y)]) => F(wrap((*y - *x).into()) as f32),
            ("degreesDifferenceAbs", "(FF)F", [F(x), F(y)]) => {
                F(wrap((*y - *x).into()).abs() as f32)
            }
            ("rotLerp", "(FFF)F", [F(t), F(x), F(y)]) => {
                F(*x + *t * (wrap((*y - *x).into()) as f32))
            }
            ("abs", "(F)F", [F(x)]) => F(x.abs()),
            ("equal", "(FF)Z", [F(x), F(y)]) => I(((*x - *y).abs() < 1.0e-5) as i32),
            ("sqrt", "(F)F", [F(x)]) => F(x.sqrt()),
            ("ceil", "(F)I", [F(x)]) if x.is_finite() => {
                let q = *x as i32;
                I(if *x > q as f32 { q.wrapping_add(1) } else { q })
            }
            ("frac", "(F)F", [F(x)]) => F(*x - floor((*x).into())? as f32),
            ("clamp", "(JJJ)J", [J(x), J(lo), J(hi)]) if lo <= hi => J((*x).clamp(*lo, *hi)),
            ("positiveModulo", "(DD)D", [D(x), D(y)]) => D((x % y + y) % y),
            ("clamp", "(DDD)D", [D(x), D(lo), D(hi)]) if x.is_finite() && lo <= hi => {
                D(x.clamp(*lo, *hi))
            }
            ("clamp", "(FFF)F", [F(x), F(lo), F(hi)]) if x.is_finite() && lo <= hi => {
                F(x.clamp(*lo, *hi))
            }
            ("clamp", "(III)I", [I(x), I(lo), I(hi)]) if lo <= hi => I((*x).clamp(*lo, *hi)),
            ("floor", "(D)I", [D(x)]) => I(floor(*x)?),
            ("floor", "(F)I", [F(x)]) => I(floor((*x).into())?),
            ("sign", "(D)I", [D(x)]) => I(sign(finite(*x)?) as i32),
            ("lerp", "(DDD)D", [D(t), D(lo), D(hi)]) => D(*lo + *t * (*hi - *lo)),
            ("lerp", "(FFF)F", [F(t), F(lo), F(hi)]) => F(*lo + *t * (*hi - *lo)),
            _ => return Err(bad()),
        },
        "java/lang/Math" => match key {
            ("sin", "(D)D", [D(x)]) => D(x.sin()),
            ("cos", "(D)D", [D(x)]) => D(x.cos()),
            ("tan", "(D)D", [D(x)]) => D(x.tan()),
            ("atan", "(D)D", [D(x)]) => D(x.atan()),
            ("asin", "(D)D", [D(x)]) => D(x.asin()),
            ("acos", "(D)D", [D(x)]) => D(x.acos()),
            ("atan2", "(DD)D", [D(y), D(x)]) => D(y.atan2(*x)),
            ("rint", "(D)D", [D(x)]) => D(x.round_ties_even()),
            ("toRadians", "(D)D", [D(x)]) => D(x.to_radians()),
            ("toDegrees", "(D)D", [D(x)]) => D(x.to_degrees()),
            ("exp", "(D)D", [D(x)]) => D(x.exp()),
            ("log", "(D)D", [D(x)]) => D(x.ln()),
            ("log10", "(D)D", [D(x)]) => D(x.log10()),
            ("log1p", "(D)D", [D(x)]) => D(x.ln_1p()),
            ("cbrt", "(D)D", [D(x)]) => D(x.cbrt()),
            ("ulp", "(F)F", [F(x)]) => F(ulp(*x)),
            ("clamp", "(JII)I", [J(x), I(a), I(b)]) if a <= b => {
                I((*x).clamp((*a).into(), (*b).into()) as i32)
            }
            ("clamp", "(JJJ)J", [J(x), J(a), J(b)]) if a <= b => J((*x).clamp(*a, *b)),
            ("clamp", "(DDD)D", [D(x), D(a), D(b)]) if ordered(*a, *b) => D(max(*a, min(*b, *x))),
            ("clamp", "(FFF)F", [F(x), F(a), F(b)]) if ordered((*a).into(), (*b).into()) => {
                F(max((*a).into(), min((*b).into(), (*x).into())) as f32)
            }
            ("multiplyExact", "(II)I", [I(x), I(y)]) => {
                I(x.checked_mul(*y).ok_or("integer overflow")?)
            }
            ("toIntExact", "(J)I", [J(x)]) => I((*x).try_into().map_err(|_| "integer overflow")?),
            ("floorDiv", "(II)I", [I(x), I(y)]) if *y != 0 => I(floor_div(*x, *y)),
            ("floorMod", "(JI)I", [J(x), I(y)]) if *y != 0 => {
                let r = x.wrapping_rem((*y).into()) as i32;
                I(if r != 0 && (r ^ y) < 0 {
                    r.wrapping_add(*y)
                } else {
                    r
                })
            }
            ("abs", "(I)I", [I(x)]) => I(x.wrapping_abs()),
            ("abs", "(J)J", [J(x)]) => J(x.wrapping_abs()),
            ("abs", "(D)D", [D(x)]) => D(x.abs()),
            ("abs", "(F)F", [F(x)]) => F(x.abs()),
            ("min", "(II)I", [I(x), I(y)]) => I((*x).min(*y)),
            ("max", "(II)I", [I(x), I(y)]) => I((*x).max(*y)),
            ("min", "(JJ)J", [J(x), J(y)]) => J((*x).min(*y)),
            ("max", "(JJ)J", [J(x), J(y)]) => J((*x).max(*y)),
            ("min", "(DD)D", [D(x), D(y)]) => D(min(*x, *y)),
            ("max", "(DD)D", [D(x), D(y)]) => D(max(*x, *y)),
            ("min", "(FF)F", [F(x), F(y)]) => F(min((*x).into(), (*y).into()) as f32),
            ("max", "(FF)F", [F(x), F(y)]) => F(max((*x).into(), (*y).into()) as f32),
            ("floor", "(D)D", [D(x)]) => D(x.floor()),
            ("ceil", "(D)D", [D(x)]) => D(x.ceil()),
            ("round", "(D)J", [D(x)]) => J(rounded(*x) as i64),
            ("round", "(F)I", [F(x)]) => I(rounded((*x).into()) as i32),
            ("pow", "(DD)D", [D(x), D(y)]) if x.is_finite() && y.is_finite() => D(x.powf(*y)),
            ("sqrt", "(D)D", [D(x)]) => D(x.sqrt()),
            ("expm1", "(D)D", [D(x)]) => D(x.exp_m1()),
            ("signum", "(D)D", [D(x)]) => D(sign(*x)),
            ("signum", "(F)F", [F(x)]) => F(sign((*x).into()) as f32),
            ("nextUp", "(F)F", [F(x)]) => F(x.next_up()),
            ("nextDown", "(F)F", [F(x)]) => F(x.next_down()),
            ("nextUp", "(D)D", [D(x)]) => D(x.next_up()),
            ("nextDown", "(D)D", [D(x)]) => D(x.next_down()),
            ("floorMod", "(II)I", [I(x), I(y)]) if *y != 0 => {
                let r = x.wrapping_rem(*y);
                I(if r != 0 && (r ^ y) < 0 {
                    r.wrapping_add(*y)
                } else {
                    r
                })
            }
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    })
}
