#[cfg(feature = "rand")]
pub use rand_core::Rng;

#[cfg(not(feature = "rand"))]
pub trait Rng {
    /// Return the next random `u32`.
    fn next_u32(&mut self) -> u32;

    /// Return the next random `u64`.
    fn next_u64(&mut self) -> u64;

    /// Fill `dest` with random data.
    ///
    /// This method should guarantee that `dest` is entirely filled
    /// with new data, and may panic if this is impossible
    /// (e.g. reading past the end of a file that is being used as the
    /// source of randomness).
    fn fill_bytes(&mut self, dst: &mut [u8]);
}

pub trait FloatRng: Rng {
    /// Returns a random `f32` in the interval [0, 1)
    fn rand_f32(&mut self) -> f32 {
        (self.next_u32() >> (32 - f32::MANTISSA_DIGITS)) as f32 * f32::EPSILON
    }

    /// Returns a random `f64` in the interval [0, 1)
    fn rand_f64(&mut self) -> f64 {
        (self.next_u64() >> (64 - f64::MANTISSA_DIGITS)) as f64 * f64::EPSILON
    }

    /// Returns a random `f32`
    fn next_f32(&mut self) -> f32 {
        f32::from_bits(self.next_u32())
    }

    /// Returns a random `f64`
    fn next_f64(&mut self) -> f64 {
        f64::from_bits(self.next_u64())
    }
}

impl<T> FloatRng for T where T: Rng {}
