use vexide_devices::adi::AdiPort;

use core::arch::arm::{uint32x4_t, vaddq_u32, veorq_u32, vld1q_u32, vorrq_u32, vshlq_n_u32, vshrq_n_u32, vst1q_u32};

use crate::{FeedRng, Rng, get_adi};
use crate::chacha::permute;

#[allow(unsafe_op_in_unsafe_fn)]
macro_rules! rotl {
    ($vector:expr, $n:literal) => {
        vorrq_u32(vshlq_n_u32($vector, $n), vshrq_n_u32($vector, 32 - $n))
    };
}

unsafe fn load_u32x4(x: u128) -> uint32x4_t {
    let lanes = [
        x as u32,
        (x >> 32) as u32,
        (x >> 64) as u32,
        (x >> 96) as u32,
    ];
    unsafe { vld1q_u32(lanes.as_ptr()) }
}

pub struct SimdRng<'a> {
    unsafe state: [uint32x4_t; 4],
    ports: &'a [AdiPort],
    buffer: u128,
    feed_buffer: u128
}

const IV: [u32; 16] = permute([
    0x000000, 0xdeadbeef, 0xd15ea5e, 0x676767,
    0x61707865, 0x3320646e, 0x79622d32, 0x6b206574,  // chacha20 constants
    0x000000, 0xdeadbeef, 0xd15ea5e, 0x676767,
    0x61707865, 0x3320646e, 0x79622d32, 0x6b206574,
]);

impl<'a> SimdRng<'a> {
    pub fn new(ports: &'a [AdiPort]) -> Self {
        unsafe {
            let mut rng = SimdRng {
                state: [
                    vld1q_u32(IV.as_ptr()), vld1q_u32(IV[4..].as_ptr()),
                    vld1q_u32(IV[8..].as_ptr()), vld1q_u32(IV[12..].as_ptr()),
                ],
                buffer: 0, feed_buffer: 0,
                ports
            };
            rng.step();
            rng.feed_adi();

            rng
        }
    }

    unsafe fn step(&mut self) {
        unsafe {
            let t = vshlq_n_u32(self.state[1], 9);
            self.state[2] = veorq_u32(self.state[2], self.state[0]);
            self.state[3] = veorq_u32(self.state[3], self.state[1]);
            self.state[1] = veorq_u32(self.state[1], self.state[2]);
            self.state[0] = veorq_u32(self.state[0], self.state[3]);

            self.state[2] = veorq_u32(self.state[2], t);
            self.state[3] = rotl!(self.state[3], 11);
        }
    }

    pub fn feed_adi(&mut self) {
        for (index, port) in self.ports.chunks_exact(4).enumerate(){
            let data = [get_adi(&port[0]), get_adi(&port[1]), get_adi(&port[2]), get_adi(&port[3])];

            unsafe {
                let vector = vld1q_u32(data.as_ptr());
                self.state[index % 4] = veorq_u32(self.state[index % 4], vector);
                self.step();
            }
        }
    }

    fn fill_buffer(&mut self) {
        let mut values = [0u32; 4];
        unsafe {
            vst1q_u32(
                values.as_mut_ptr(),
                vaddq_u32(rotl!(vaddq_u32(self.state[0], self.state[3]), 7), self.state[0]),
            );
            self.step();
        };

        self.buffer = ((values[0] as u128) << 96)
            | ((values[1] as u128) << 64)
            | ((values[2] as u128) << 32)
            | (values[3] as u128);
    }
}

impl<'a> Rng for SimdRng<'a> {
    fn next_u32(&mut self) -> u32 {
        if self.buffer == 0 {
            self.fill_buffer();
        }

        let result = self.buffer as u32;
        self.buffer >>= 32;
        result
    }

    fn next_u64(&mut self) -> u64 {
        if self.buffer == 0 {
            self.fill_buffer();
        }

        let result = self.buffer as u64;
        self.buffer >>= 64;
        result
    }

    fn fill_bytes(&mut self, dst: &mut [u8]) {
        let mut chunks = dst.chunks_exact_mut(16);
        for chunk in &mut chunks {
            self.fill_buffer();
            chunk.copy_from_slice(
                self.buffer.to_le_bytes().as_ref()
            );
        }

        let rem = chunks.into_remainder();
        if !rem.is_empty() {
            self.fill_buffer();
            rem.copy_from_slice(
                &self.buffer.to_le_bytes().as_ref()[..rem.len()]
            );
        }
    }
}

macro_rules! impl_feed {
    ($utype:ty, $ftype:ty, $itype:ty, $bit_length:literal) => {
        impl FeedRng<$utype> for SimdRng<'_> {
            fn feed(&mut self, source: $utype) {
                if self.buffer >> 8 != 0 {
                    unsafe { self.state[1] = veorq_u32(self.state[1], load_u32x4(self.buffer)); }
                }

                self.buffer <<= $bit_length;
                self.buffer |= source as u128;
                unsafe { self.step(); }
            }
        }

        impl FeedRng<$ftype> for SimdRng<'_> {
            fn feed(&mut self, source: $ftype) {
                self.feed(source.to_bits());
            }
        }

        impl FeedRng<$itype> for SimdRng<'_> {
            fn feed(&mut self, source: $itype) {
                self.feed(source as $utype);
            }
        }
    };
}

impl_feed!(u32, f32, i32, 32);
impl_feed!(u64, f64, i64, 64);

impl FeedRng<u8> for SimdRng<'_> {
    fn feed(&mut self, source: u8) {
        if self.buffer >> 8 != 0 {
            unsafe { self.state[1] = veorq_u32(self.state[1], load_u32x4(self.buffer)); }
        }

        self.buffer <<= 8;
        self.buffer |= source as u128;
        unsafe { self.step(); }
    }
}

impl FeedRng<&[u8]> for SimdRng<'_> {
    fn feed(&mut self, source: &[u8]) {
        for byte in source {
            self.feed(*byte);
        }
    }
}
