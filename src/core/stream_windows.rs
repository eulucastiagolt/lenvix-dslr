use crate::core::i18n::tr;
use std::collections::HashSet;

pub fn unavailable() -> String {
    tr("Device selection requires Linux. On Windows, enable Virtual webcam in Lenvix.")
}

#[derive(Debug)]
pub struct LoopbackDevInfo {
    pub nr: u32,
    pub card: String,
    pub in_use: bool,
}

use std::{
    ptr,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{Memory::*, Registry::*},
    },
    core::w,
};

const NAME: &str = "Lenvix";
const HEADER: usize = 96;
const PREFIX: usize = 32;

struct Queue {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    stride: usize,
    seq: u32,
    start: Instant,
}

impl Queue {
    fn open(w: u32, h: u32, fps: u32) -> Result<Self, String> {
        let stride = (PREFIX + w as usize * h as usize * 3 / 2).next_multiple_of(32);
        let size = HEADER + 3 * stride;
        let start = Instant::now();
        loop {
            unsafe {
                let handle = CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    ptr::null(),
                    PAGE_READWRITE,
                    0,
                    size as u32,
                    w!("Local\\Lenvix.Video.v1"),
                );
                if handle.is_null() {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    CloseHandle(handle);
                    if start.elapsed() > Duration::from_millis(500) {
                        return Err(tr(
                            "Another Lenvix window is using the virtual camera.",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                    continue;
                }
                let view = MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, size);
                if view.Value.is_null() {
                    let e = std::io::Error::last_os_error();
                    CloseHandle(handle);
                    return Err(e.to_string());
                }
                let q = Self {
                    handle,
                    view,
                    stride,
                    seq: 0,
                    start,
                };
                for i in 0..3 {
                    q.store(3 + i, (HEADER + i * stride) as u32);
                }
                q.store(6, 0x3158564c);
                q.store(7, w);
                q.store(8, h);
                q.store(10, 10_000_000 / fps.max(1));
                q.store(2, 1);
                return Ok(q);
            }
        }
    }
    fn store(&self, index: usize, value: u32) {
        unsafe {
            AtomicU32::from_ptr(self.view.Value.cast::<u32>().add(index))
                .store(value, Ordering::Release);
        }
    }
    fn publish(&mut self, src: &[u8], w: usize) {
        self.seq = self.seq.wrapping_add(1);
        self.store(0, self.seq);
        let offset = HEADER + self.seq as usize % 3 * self.stride;
        unsafe {
            let slot = self.view.Value.cast::<u8>().add(offset);
            slot.cast::<u64>()
                .write((self.start.elapsed().as_nanos() / 100) as u64);
            let dst = std::slice::from_raw_parts_mut(slot.add(PREFIX), src.len() / 4 * 3);
            nv12(src, w, dst);
        }
        self.store(1, self.seq);
        self.store(2, 2);
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.store(2, 3);
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.handle);
        }
    }
}

fn nv12(src: &[u8], width: usize, dst: &mut [u8]) {
    let (y, uv) = dst.split_at_mut(src.len() / 2);
    for (out, pixel) in y.iter_mut().zip(src.chunks_exact(2)) {
        *out = pixel[0];
    }
    for (rows, out) in src.chunks_exact(4 * width).zip(uv.chunks_exact_mut(width)) {
        let (a, b) = rows.split_at(2 * width);
        for ((x, z), v) in a.chunks_exact(2).zip(b.chunks_exact(2)).zip(out) {
            *v = (x[1] as u16 + z[1] as u16).div_ceil(2) as u8;
        }
    }
}

pub struct LoopbackWriter {
    nr: u32,
    dims: (u32, u32),
    fps: u32,
    queue: Option<Queue>,
}

impl LoopbackWriter {
    pub fn path(&self) -> &str {
        NAME
    }
    pub fn card_name(&self) -> String {
        NAME.into()
    }
    pub fn device_nr(&self) -> u32 {
        self.nr
    }
    pub fn dims(&self) -> (u32, u32) {
        self.dims
    }
    pub fn set_fps(&mut self, fps: u32) {
        if self.fps != fps {
            self.queue = None;
            self.fps = fps;
        }
    }
    pub fn ensure_format(&mut self, w: u32, h: u32) -> Result<(), String> {
        if self.dims != (w, h) {
            self.queue = None;
            self.dims = (w, h);
        }
        Ok(())
    }
    pub fn write_frame(&mut self, src: &[u8]) -> Result<(), String> {
        let (w, h) = self.dims;
        if w == 0
            || h == 0
            || w > 8192
            || h > 8192
            || (w | h) & 1 != 0
            || src.len() != w as usize * h as usize * 2
        {
            return Err(tr("Invalid virtual camera frame size."));
        }
        if self.queue.is_none() {
            self.queue = Some(Queue::open(w, h, self.fps)?);
        }
        self.queue.as_mut().unwrap().publish(src, w as usize);
        Ok(())
    }
}

pub fn ensure_loopback(nr: u32, _: &str) -> Result<LoopbackWriter, String> {
    let mut key = ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CLASSES_ROOT,
            w!(r"CLSID\{DAE6571C-2526-46BD-AB67-6AA1E03E5D48}\InprocServer32"),
            0,
            KEY_READ,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return Err(tr(
                "Run Install-Camera.cmd from the Lenvix folder and try again.",
            ));
        }
        RegCloseKey(key);
    }
    Ok(LoopbackWriter {
        nr,
        dims: (0, 0),
        fps: 30,
        queue: None,
    })
}

#[test]
fn converts_yuyv_to_nv12() {
    let mut dst = [0; 6];
    nv12(&[1, 10, 2, 20, 3, 14, 4, 28], 2, &mut dst);
    assert_eq!(dst, [1, 2, 3, 4, 12, 24]);
}
pub fn list_loopback_devices_detailed() -> Vec<LoopbackDevInfo> {
    Vec::new()
}

pub fn open_requested_loopback(nr: u32, label: &str) -> Result<LoopbackWriter, String> {
    ensure_loopback(nr, label)
}

pub fn create_or_find_free_loopback(_: &HashSet<u32>, _: &str) -> Result<LoopbackWriter, String> {
    Err(unavailable())
}
