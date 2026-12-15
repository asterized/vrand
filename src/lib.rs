#![no_std]
#![feature(stdarch_arm_neon_intrinsics)]
#![feature(unsafe_fields)]

#[cfg(feature = "rand")]
pub(crate) use rand_core::Rng;

#[cfg(not(feature = "rand"))]
mod rng;
#[cfg(not(feature = "rand"))]
pub(crate) use rng::Rng;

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

pub trait FeedRng<T> {
    fn feed(&mut self, source: T);
}

#[derive(Debug, Clone)]
pub struct ScalarRng<'a> {
    state: [u32; 4],
    ports: &'a [AdiPort]
}

impl<'a> ScalarRng<'a> {
    pub const fn new(ports: &'a [AdiPort]) -> ScalarRng<'a> {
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

    fn feed_adi(&mut self) {
        for (index, port) in self.ports.iter().enumerate() {
            self.state[index % 4] ^= get_adi(port);
        }

        self.step();
    }
}

impl<'a> Rng for ScalarRng<'a> {
    fn next_u32(&mut self) -> u32 {
        self.step();
        (self.state[0].wrapping_add(self.state[3])).rotate_left(7) + self.state[0]
    }

    fn next_u64(&mut self) -> u64 {
        ((self.next_u32() as u64) << 32) | self.next_u32() as u64
    }

    fn fill_bytes(&mut self, dst: &mut [u8]) {
        let mut chunks = dst.chunks_exact_mut(4);
        for chunk in &mut chunks {
            chunk.copy_from_slice(
                self.next_u32().to_le_bytes().as_ref()
            );
        }

        let rem = chunks.into_remainder();
        if !rem.is_empty() {
            rem.copy_from_slice(
                &self.next_u32().to_le_bytes().as_ref()[..rem.len()]
            );
        }
    }
}

impl FeedRng<u32> for ScalarRng<'_> {
    fn feed(&mut self, source: u32) {
        self.state[0] ^= source;
        self.step();
    }
}

impl FeedRng<f32> for ScalarRng<'_> {
    fn feed(&mut self, source: f32) {
        self.feed(source.to_bits())
    }
}

impl FeedRng<u64> for ScalarRng<'_> {
    fn feed(&mut self, source: u64) {
        self.state[0] ^= (source >> 32) as u32;
        self.state[2] ^= (source & (u32::MAX as u64)) as u32;
        self.step();
    }
}

impl FeedRng<f64> for ScalarRng<'_> {
    fn feed(&mut self, source: f64) {
        self.feed(source.to_bits())
    }
}

impl FeedRng<&[u8]> for ScalarRng<'_> {
    fn feed(&mut self, source: &[u8]) {
        for bytes in source.chunks_exact(4) {
            let block = u32::from_le_bytes(bytes.try_into().unwrap());
            self.state[(block & 0b11) as usize] ^= block;
        }
        self.step();
    }
}

impl FeedRng<()> for ScalarRng<'_> {
    fn feed(&mut self, _: ()) {
        unsafe {
            self.feed(vexBatteryCapacityGet());
            self.state[1] ^= vexBatteryCurrentGet() as u32;
            self.state[3] ^= vexBatteryVoltageGet() as u32;
            self.feed(vexSystemPowerupTimeGet());
        }
        self.step();
        self.feed_adi();
    }
}

type SystemRng = simdrng::SimdRng;
