// Little endian tables in the layouts of the WGSL structs, written word by word as the JavaScript fills its typed arrays.

// A table of 32 bit words, each a u32 or the bits of an f32.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words(pub Vec<u32>);

impl Words {
    // `n` zero words.
    pub fn zeros(n: usize) -> Words {
        Words(vec![0; n])
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    // Stores a number as float32, as a Float32Array element assignment does.
    pub fn f(&mut self, i: usize, v: f64) {
        self.0[i] = (v as f32).to_bits();
    }

    // Stores consecutive floats from word `i` on.
    pub fn fs(&mut self, i: usize, values: &[f64]) {
        for (k, &v) in values.iter().enumerate() {
            self.f(i + k, v);
        }
    }

    // Stores a u32, as a Uint32Array element assignment does.
    pub fn u(&mut self, i: usize, v: u32) {
        self.0[i] = v;
    }

    pub fn get_f(&self, i: usize) -> f32 {
        f32::from_bits(self.0[i])
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
}

// Bytes of float32 values.
pub fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

// Bytes of numbers stored as float32, as a Float32Array built from them.
pub fn f64_as_f32_bytes(values: &[f64]) -> Vec<u8> {
    values.iter().flat_map(|&v| (v as f32).to_le_bytes()).collect()
}

// Bytes of u32 values.
pub fn u32_bytes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

// Bytes of u16 values.
pub fn u16_bytes(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

// The bytes of a buffer made by createBufferWith in host/web/gpu/lensBuffers.js: padded with zeros to a multiple of 16 bytes, at least 16.
pub fn padded16(mut bytes: Vec<u8>) -> Vec<u8> {
    let size = 16usize.max(bytes.len().div_ceil(16) * 16);
    bytes.resize(size, 0);
    bytes
}

// The bytes of a buffer of at least `min` bytes, padded with zeros, as a buffer created at a size and then written.
pub fn padded_to(mut bytes: Vec<u8>, min: usize) -> Vec<u8> {
    if bytes.len() < min {
        bytes.resize(min, 0);
    }
    bytes
}

// Float32 to IEEE 754 binary16 bits with rounding to nearest.
// It rounds ties up in magnitude and flushes values below the subnormal range to zero, which a correctly rounding conversion does not, so the JavaScript bits are kept.
pub fn to_half_js(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as i32;
    let exp = ((x >> 23) & 0xff) as i32 - 112;
    let mant = (x & 0x7fffff) as i32;
    if exp >= 31 {
        return (sign | 0x7c00) as u16;
    }
    if exp <= 0 {
        if exp < -10 {
            return sign as u16;
        }
        let m = (mant | 0x800000) >> (1 - exp);
        return (sign | ((m + 0x1000) >> 13)) as u16;
    }
    (sign | ((exp << 10) + ((mant + 0x1000) >> 13))) as u16
}

// Float16 bits to a number.
pub fn from_half(h: u16) -> f32 {
    half::f16::from_bits(h).to_f32()
}
