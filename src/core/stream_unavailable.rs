use crate::core::i18n::tr;
use std::collections::HashSet;

pub fn unavailable() -> String {
    tr("Virtual webcam output is currently available on Linux only.")
}

#[derive(Debug)]
pub struct LoopbackDevInfo {
    pub nr: u32,
    pub card: String,
    pub in_use: bool,
}

pub enum LoopbackWriter {}

impl LoopbackWriter {
    pub fn path(&self) -> &str {
        match *self {}
    }

    pub fn card_name(&self) -> String {
        match *self {}
    }

    pub fn device_nr(&self) -> u32 {
        match *self {}
    }

    pub fn dims(&self) -> (u32, u32) {
        match *self {}
    }

    pub fn ensure_format(&mut self, _: u32, _: u32) -> Result<(), String> {
        match *self {}
    }

    pub fn write_frame(&mut self, _: &[u8]) -> Result<(), String> {
        match *self {}
    }
}

pub fn list_loopback_devices_detailed() -> Vec<LoopbackDevInfo> {
    Vec::new()
}

pub fn ensure_loopback(_: u32, _: &str) -> Result<LoopbackWriter, String> {
    Err(unavailable())
}

pub fn open_requested_loopback(nr: u32, label: &str) -> Result<LoopbackWriter, String> {
    ensure_loopback(nr, label)
}

pub fn create_or_find_free_loopback(_: &HashSet<u32>, _: &str) -> Result<LoopbackWriter, String> {
    Err(unavailable())
}
