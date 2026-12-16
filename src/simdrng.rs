//! 128-bit NEON implementation of the Xoshiro128++ pseudorandom number generator
use vex_sdk::{vexBatteryCapacityGet, vexBatteryCurrentGet, vexBatteryVoltageGet, vexSystemPowerupTimeGet};

use vexide_devices::adi::AdiPort;

use core::arch::arm::{uint32x4_t, vsetq_lane_u32, vld1q_u32, vmovq_n_u32, vst1q_lane_u32};
use core::arch::arm::{vaddq_u32, veorq_u32, vorrq_u32, vshlq_n_u32, vshrq_n_u32};

use crate::{Feed, RngFeed, Rng, get_adi};
use crate::chacha::permute;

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

pub struct SimdRng<const N: usize> {
    state: [uint32x4_t; 4],
    ports: [AdiPort; N],
    buffer: u128,
}

const IV: [u32; 16] = permute([
    0x000000, 0xdeadbeef, 0xd15ea5e, 0x676767,
    0x61707865, 0x3320646e, 0x79622d32, 0x6b206574,  // chacha20 constants
    0x000000, 0xdeadbeef, 0xd15ea5e, 0x676767,
    0x61707865, 0x3320646e, 0x79622d32, 0x6b206574,
]);

impl<const N: usize> SimdRng<N> {
    pub fn new(ports: [AdiPort; N]) -> Self {
        unsafe {
            let mut rng = SimdRng {
                state: [
                    vld1q_u32(IV.as_ptr()), vld1q_u32(IV[4..].as_ptr()),
                    vld1q_u32(IV[8..].as_ptr()), vld1q_u32(IV[12..].as_ptr()),
                ],
                buffer: 0,
                ports
            };
            rng.step();
            rng.feed_adi();
            rng.jump::<3>();
            rng.jump::<1>();
            rng.step();

            rng
        }
    }

    unsafe fn step(&mut self) {
        unsafe {
            let t = vshlq_n_u32(self.state[1], 9); // s1 << 9
            self.state[2] = veorq_u32(self.state[2], self.state[0]); // s2 ^ s0
            self.state[3] = veorq_u32(self.state[3], self.state[1]); // s3 ^ s1
            self.state[1] = veorq_u32(self.state[1], self.state[2]); // s1 ^ s2
            self.state[0] = veorq_u32(self.state[0], self.state[3]); // s0 ^ s3

            self.state[2] = veorq_u32(self.state[2], t); // s2 ^ t
            self.state[3] = rotl!(self.state[3], 11); // s3 >>> 11
        }
    }

    /// Updates the state of the PRNG with values from ADI input
    pub fn feed_adi(&mut self) {
        let values = self.ports.chunks(4)
            .map(|chunk| {
                let mut block = [0, 0, 0, 0];
                for (index, port) in chunk.iter().enumerate() {
                    block[index] = get_adi(port);
                }
                block
            });

        for (index, value) in values.enumerate() {
            unsafe { 
                self.state[index] = veorq_u32(self.state[index], vld1q_u32(value.as_ptr()));
            }
        }

        unsafe { self.step(); }
    }

    // inefficient as hell but whatever
    const JUMP_CONSTS: [u32; 4] = [0xb523952e, 0x0b6f099f, 0xccf5a0ef, 0x1c580662];
    pub unsafe fn jump<const LANE: i32>(&mut self) {
        let mut s = [0u32; 4];
        let mut result = [0u32; 4];

        for i in 0..4 {
            unsafe {
                vst1q_lane_u32::<LANE>(s[i..].as_mut_ptr(), self.state[i]);
            }
        }

        for jump in Self::JUMP_CONSTS {
            for b in 0..32 {
                if jump & (1 << b) != 0 {
                    for (i, j) in result.iter_mut().zip(s.iter()) {
                        *i ^= *j;
                    }
                }
            }

            let t = s[1] << 9;
            s[2] ^= s[0];
            s[3] ^= s[1];
            s[1] ^= s[2];
            s[0] ^= s[3];

            s[2] ^= t;
            s[3] = s[3].rotate_left(11);
        }

        for i in 0..4 {
            unsafe { vsetq_lane_u32::<LANE>(result[i], self.state[i]) };
        }
    }

    fn fill_buffer(&mut self) {
        unsafe {
            self.buffer = core::mem::transmute::<uint32x4_t, u128>(
                // ((s0 + s3) >>> 7) + s0
                vaddq_u32(rotl!(vaddq_u32(self.state[0], self.state[3]), 7), self.state[0])
            ); // im sorry
            self.step();
        };
    }
}

impl<const N: usize> Rng for SimdRng<N> {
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
        let chunks = dst.as_chunks_mut::<16>();
        for chunk in chunks.0.iter_mut() {
            self.fill_buffer();
            chunk.copy_from_slice(
                self.buffer.to_le_bytes().as_ref()
            );
        }

        if !chunks.1.is_empty() {
            self.fill_buffer();
            chunks.1.copy_from_slice(
                &self.buffer.to_le_bytes().as_ref()[..chunks.1.len()]
            );
        }
        self.fill_buffer();
    }
}

impl<const N: usize> RngFeed<uint32x4_t> for SimdRng<N> {
    fn mix(&mut self, input: [uint32x4_t; 4]) {
        for (i, j) in self.state.iter_mut().zip(input.iter()) {
            *i = unsafe { veorq_u32(*i, *j) };
        }

        unsafe { self.step(); }
    }
}

macro_rules! impl_feed {
    ($utype:ty, $ftype:ty, $itype:ty, $bit_length:literal) => {
        impl<const N: usize> Feed<$utype, uint32x4_t> for SimdRng<N> {
            fn _feed(&mut self, source: $utype) -> [uint32x4_t; 4] {
                self._feed(source as u128)
            }
        }

        impl<const N: usize> Feed<$ftype, uint32x4_t> for SimdRng<N> {
            fn _feed(&mut self, source: $ftype) -> [uint32x4_t; 4] {
                self._feed(source.to_bits())
            }
        }

        impl<const N: usize> Feed<$itype, uint32x4_t> for SimdRng<N> {
            fn _feed(&mut self, source: $itype) -> [uint32x4_t; 4] {
                self._feed(source as $utype)
            }
        }
    };
}

impl_feed!(u32, f32, i32, 32);
impl_feed!(u64, f64, i64, 64);

impl<const N: usize> Feed<u128, uint32x4_t> for SimdRng<N> {
    fn _feed(&mut self, source: u128) -> [uint32x4_t; 4] {
        unsafe {
            let vec = load_u32x4(source);
            [vec.clone(), vmovq_n_u32(0u32), vmovq_n_u32(0u32), vmovq_n_u32(0u32)]
        }
    }
}

impl<const N: usize> Feed<u8, uint32x4_t> for SimdRng<N> {
    fn _feed(&mut self, source: u8) -> [uint32x4_t; 4] {
        self._feed(source as u128)
    }
}

impl<const N: usize> Feed<&[u8], uint32x4_t> for SimdRng<N> {
    fn _feed(&mut self, source: &[u8]) -> [uint32x4_t; 4] {
        let mut result = 0u128;
        for byte in source {
            result = result.rotate_left(8);
            result ^= *byte as u128;
        }

        self._feed(result)
    }
}

impl<const N: usize> Feed<(), uint32x4_t> for SimdRng<N> {
    fn _feed(&mut self, _: ()) -> [uint32x4_t; 4] {
        unsafe {
            let buf = ((vexBatteryCapacityGet().to_bits() as u128) << 96)
                | ((vexBatteryCurrentGet() as u128) << 64)
                | ((vexBatteryVoltageGet() as u128) << 32)
                | (vexSystemPowerupTimeGet() as u128);
            self._feed(buf)
        }
    }
}
