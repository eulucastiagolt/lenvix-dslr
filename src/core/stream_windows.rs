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

fn register_values(path: &str, values: &[(&str, &std::ffi::OsStr)]) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut key = ptr::null_mut();
    let result = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, path.as_ptr(), &mut key) };
    if result != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(result as i32));
    }
    let result = values.iter().try_for_each(|(name, value)| {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        let data: Vec<_> = value.encode_wide().chain([0]).collect();
        let code = unsafe {
            RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32)
        };
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(code as i32))
        }
    });
    unsafe { RegCloseKey(key) };
    result
}

fn machine_value(key: &str, name: &str) -> Option<std::ffi::OsString> {
    use std::os::windows::ffi::OsStringExt;
    let key: Vec<_> = key.encode_utf16().chain([0]).collect();
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let mut data = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&data) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != ERROR_SUCCESS || bytes < 2 {
        return None;
    }
    Some(std::ffi::OsString::from_wide(&data[..bytes as usize / 2 - 1]))
}

pub fn register_camera() -> std::io::Result<()> {
    use gtk4::glib::{ChecksumType, compute_checksum_for_data};
    use std::{env, ffi::OsStr, fs, io, path::PathBuf};
    const ID: &str = "{DAE6571C-2526-46BD-AB67-6AA1E03E5D48}";
    const CATEGORY: &str = "{860BB310-5D01-11D0-BD3B-00A0C911CE86}";
    let class = format!(r"Software\Classes\CLSID\{ID}");
    let server = format!(r"{class}\InprocServer32");
    let instance = format!(r"Software\Classes\CLSID\{CATEGORY}\Instance\{ID}");
    if let Some(path) = machine_value(&server, "") {
        let path = PathBuf::from(path);
        if !path.is_absolute() || !path.is_file()
            || machine_value(&instance, "CLSID").as_deref() != Some(OsStr::new(ID))
            || machine_value(&instance, "FriendlyName").as_deref() != Some(OsStr::new(NAME))
            || machine_value(&server, "ThreadingModel").as_deref() != Some(OsStr::new("Both"))
        {
            return Err(io::Error::other(tr("Reinstall Lenvix to repair the system camera.")));
        }
        for key in [&instance, &class] {
            let key: Vec<_> = key.encode_utf16().chain([0]).collect();
            let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
            if !matches!(status, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
        }
        return Ok(());
    }
    let exe = env::current_exe()?;
    let bin = exe.parent().ok_or_else(|| io::Error::other("lenvix.exe"))?;
    let root = bin.parent().ok_or_else(|| io::Error::other("Lenvix"))?;
    let source = if bin.ends_with("bin") { root.to_owned() } else { root.join("camera") };
    let data = fs::read(source.join("LenvixCamera.dll"))?;
    let hash = compute_checksum_for_data(ChecksumType::Sha256, &data)
        .ok_or_else(|| io::Error::other("SHA-256"))?;
    let base = env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA"))?;
    let folder = PathBuf::from(base).join("Lenvix").join("Camera");
    fs::create_dir_all(&folder)?;
    let dll = folder.join(format!("LenvixCamera-{hash}.dll"));
    if fs::read(&dll).ok().as_ref() != Some(&data) {
        let tmp = dll.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, &data)?;
        if let Err(error) = fs::rename(&tmp, &dll) {
            let _ = fs::remove_file(tmp);
            if fs::read(&dll)? != data {
                return Err(error);
            }
        }
    }
    register_values(
        &server,
        &[("", dll.as_os_str()), ("ThreadingModel", OsStr::new("Both"))],
    )?;
    register_values(
        &instance,
        &[("CLSID", OsStr::new(ID)), ("FriendlyName", OsStr::new(NAME))],
    )
}

pub fn ensure_loopback(nr: u32, _: &str) -> Result<LoopbackWriter, String> {
    register_camera().map_err(|error| {
        format!("{} {error}", tr("Could not register the Lenvix virtual camera."))
    })?;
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
