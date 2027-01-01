//! Signed 26/12/26-bit block coordinates. Packing retains the low bits.
pub fn pack_cell([x, y, z]: [i32; 3]) -> i64 {
    (((x as i64) & 0x3ffffff) << 38) | (((z as i64) & 0x3ffffff) << 12) | ((y as i64) & 0xfff)
}
pub fn unpack_cell(v: i64) -> [i32; 3] {
    [
        (v >> 38) as i32,
        ((v << 52) >> 52) as i32,
        ((v << 26) >> 38) as i32,
    ]
}
