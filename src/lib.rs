//! Implementation of the Xoshiro128++ RNG
#![no_std]
#![feature(stdarch_arm_neon_intrinsics)]

mod rng;
pub use rng::{Rng, FloatRng};

use vex_sdk::battery::{vexBatteryCapacityGet, vexBatteryCurrentGet, vexBatteryVoltageGet};
use vex_sdk::{vexDeviceAdiValueGet, vexDeviceGetByIndex, vexSystemPowerupTimeGet};

use vexide_devices::adi::AdiPort;

mod simdrng;
mod chacha;

fn get_adi(port: &AdiPort) -> u32 {
    unsafe {
        vexDeviceAdiValueGet(
            vexDeviceGetByIndex(port.expander_number().unwrap_or(21) as u32),
            port.number() as u32
        ) as u32
    }
}

pub trait Feed<T, S>: RngFeed<S> {
    /// Add a source of entropy into the RNG
    fn _feed(&mut self, source: T) -> [S; 4];

    fn feed(&mut self, source: T) {
        let src = self._feed(source);
        self.mix(src);
    }
}

pub trait RngFeed<S> {
    fn mix(&mut self, input: [S; 4]);
}

#[derive(Debug)]
pub struct ScalarRng<const N: usize> {
    state: [u32; 4],
    ports: [AdiPort; N]
}

impl<const N: usize> ScalarRng<N> {
    pub const fn new(ports: [AdiPort; N]) -> Self {
        ScalarRng { state: [0x000000, 0xdeadbeef, 0xd15ea5e, 0x676767], ports }
    }

    const fn step(&mut self) {
        let t = self.state[1] << 9;

        self.state[2] ^= self.state[0];
        self.state[3] ^= self.state[1];
        self.state[1] ^= self.state[2];
        self.state[0] ^= self.state[3];

        self.state[2] ^= t;
        self.state[3] = self.state[3].rotate_left(11);
    }

    pub fn feed_adi(&mut self) {
        for (index, port) in self.ports.iter().enumerate() {
            self.state[index % 4] ^= get_adi(port);
        }

        self.step();
    }
}

impl<const N: usize> Rng for ScalarRng<N> {
    fn next_u32(&mut self) -> u32 {
        self.step();
        (self.state[0].wrapping_add(self.state[3])).rotate_left(7) + self.state[0]
    }

    fn next_u64(&mut self) -> u64 {
        ((self.next_u32() as u64) << 32) | self.next_u32() as u64
    }

    fn fill_bytes(&mut self, dst: &mut [u8]) {
        let chunks = dst.as_chunks_mut::<4>();
        for chunk in chunks.0 {
            chunk.copy_from_slice(
                self.next_u32().to_le_bytes().as_ref()
            );
        }

        if !chunks.1.is_empty() {
            chunks.1.copy_from_slice(
                &self.next_u32().to_le_bytes().as_ref()[..chunks.1.len()]
            );
        }
    }
}

impl<const N: usize> RngFeed<u32> for ScalarRng<N> {
    fn mix(&mut self, input: [u32; 4]) {
        for (i, j) in self.state.iter_mut().zip(input.iter()) {
            *i ^= *j;
        }
        self.step()
    }
}

impl<const N: usize> Feed<u32, u32> for ScalarRng<N> {
    fn _feed(&mut self, source: u32) -> [u32; 4] {
        [source, 0, 0, 0]
    }
}

impl<const N: usize> Feed<f32, u32> for ScalarRng<N> {
    fn _feed(&mut self, source: f32) -> [u32; 4] {
        self._feed(source.to_bits())
    }
}

impl<const N: usize> Feed<u64, u32> for ScalarRng<N> {
    fn _feed(&mut self, source: u64) -> [u32; 4] {
        [(source >> 32) as u32, (source & (u32::MAX as u64)) as u32, 0, 0]
    }
}

impl<const N: usize> Feed<f64, u32> for ScalarRng<N> {
    fn _feed(&mut self, source: f64) -> [u32; 4] {
        self._feed(source.to_bits())
    }
}

impl<const N: usize> Feed<&[u8], u32> for ScalarRng<N> {
    fn _feed(&mut self, source: &[u8]) -> [u32; 4] {
        let mut output = [0u32; 4];
        for bytes in source.as_chunks::<4>().0 {
            let block = u32::from_le_bytes(*bytes);
            output[(block & 0b11) as usize] ^= block;
        }

        output
    }
}

impl<const N: usize> Feed<(), u32> for ScalarRng<N> {
    fn _feed(&mut self, _: ()) -> [u32; 4] {
        unsafe {
            [
                vexBatteryCapacityGet().to_bits() as u32, vexBatteryCurrentGet() as u32,
                vexBatteryVoltageGet() as u32, vexSystemPowerupTimeGet() as u32
            ]
        }
    }
}

pub type SystemRng<const N: usize> = simdrng::SimdRng<N>;
