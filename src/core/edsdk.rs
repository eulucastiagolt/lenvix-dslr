use super::config::{CfgKind, CfgNode, CfgValue};
#[cfg(windows)]
use libloading::os::windows::Library;
#[cfg(target_os = "linux")]
use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    path::{Path, PathBuf},
    ptr::null_mut,
    rc::Rc,
    time::{Duration, Instant},
};

type Handle = *mut c_void;
type Callback = unsafe extern "system" fn(u32, Handle, Handle) -> u32;
const OUTPUT: u32 = 0x500;
const MODE: u32 = 0x501;
const SAVE_TO: u32 = 11;
const TRANSFER: u32 = 0x208;
const SHUTTER: u32 = 4;
const PRESS_FULL: i32 = 3;
const RELEASE: i32 = 0;
const PROPERTIES: [(u32, &str, &str); 3] = [
    (0x402, "iso", "ISO"),
    (0x405, "aperture", "Aperture"),
    (0x406, "shutterspeed", "Shutter speed"),
];

#[repr(C)]
struct Device {
    port: [u8; 256],
    model: [u8; 256],
    subtype: u32,
    reserved: u32,
}

#[repr(C)]
struct Descriptor {
    form: i32,
    access: i32,
    count: i32,
    values: [i32; 128],
}

#[repr(C)]
struct Item {
    size: u64,
    folder: i32,
    group: u32,
    option: u32,
    name: [u8; 256],
    format: u32,
    date: u32,
}

#[repr(C)]
struct Capacity {
    clusters: i32,
    sector: i32,
    reset: i32,
}

macro_rules! sdk {
    ($($name:ident($($arg:ty),*)),* $(,)?) => {
        #[allow(non_snake_case)]
        pub struct Sdk {
            library_path: PathBuf,
            $($name: unsafe extern "system" fn($($arg),*) -> u32,)*
            _library: Library,
        }
        #[allow(non_snake_case)]
        impl Sdk {
            fn load(path: &Path) -> Result<Self, String> {
                unsafe {
                    #[cfg(target_os = "linux")]
                    let library = Library::open(Some(path), RTLD_NOW | RTLD_LOCAL)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    #[cfg(windows)]
                    let library = Library::load_with_flags(path, 0x100 | 0x800)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    $(
                        let $name: unsafe extern "system" fn($($arg),*) -> u32 =
                            *library.get(stringify!($name).as_bytes())
                                .map_err(|e| format!("{}: {e}", stringify!($name)))?;
                    )*
                    let initialize = library.get::<unsafe extern "system" fn() -> u32>(b"EdsInitializeSDK")
                        .map_err(|error| error.to_string())?;
                    check("EdsInitializeSDK", initialize())?;
                    Ok(Self { $($name,)* library_path: path.to_owned(), _library: library })
                }
            }
        }
    }
}

sdk!(
    EdsTerminateSDK(),
    EdsGetEvent(),
    EdsGetCameraList(*mut Handle),
    EdsGetChildCount(Handle, *mut u32),
    EdsGetChildAtIndex(Handle, i32, *mut Handle),
    EdsGetDeviceInfo(Handle, *mut Device),
    EdsOpenSession(Handle),
    EdsCloseSession(Handle),
    EdsRelease(Handle),
    EdsGetPropertyData(Handle, u32, i32, u32, *mut u32),
    EdsSetPropertyData(Handle, u32, i32, u32, *const u32),
    EdsGetPropertyDesc(Handle, u32, *mut Descriptor),
    EdsCreateMemoryStream(u64, *mut Handle),
    EdsCreateEvfImageRef(Handle, *mut Handle),
    EdsDownloadEvfImage(Handle, Handle),
    EdsGetLength(Handle, *mut u64),
    EdsGetPointer(Handle, *mut Handle),
    EdsSendCommand(Handle, u32, i32),
    EdsSetCapacity(Handle, Capacity),
    EdsSetObjectEventHandler(Handle, u32, Option<Callback>, Handle),
    EdsGetDirectoryItemInfo(Handle, *mut Item),
    EdsDownload(Handle, u64, Handle),
    EdsDownloadComplete(Handle),
    EdsDownloadCancel(Handle),
);

fn check(operation: &str, code: u32) -> Result<(), String> {
    match code {
        0 => Ok(()),
        0x8d01 => Err("A Canon não conseguiu focar. Verifique o foco da lente.".into()),
        0x8d06 => Err("A Canon solicitou um cartão de memória para fotografar.".into()),
        0x8d07 => Err("A Canon recusou a captura por erro no cartão de memória (0x8D07). Confira o aviso na câmera.".into()),
        0x8d08 => Err("O cartão da câmera está protegido contra gravação.".into()),
        0x81 | 0x2019 => Err(format!("EDSDK {operation}: Camera busy (0x{code:X})")),
        _ => Err(format!("EDSDK {operation}: 0x{code:08X}")),
    }
}

fn string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

struct Object {
    sdk: Rc<Sdk>,
    raw: Handle,
}
impl Drop for Object {
    fn drop(&mut self) {
        unsafe {
            (self.sdk.EdsRelease)(self.raw);
        }
    }
}
impl Drop for Sdk {
    fn drop(&mut self) {
        unsafe {
            (self.EdsTerminateSDK)();
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_library(configured: Option<&Path>, documents: Option<&Path>) -> Result<Option<PathBuf>, String> {
    const RELATIVE: &str = "EDSDK/Library/x86_64/libEDSDK.so";
    if let Some(dir) = configured {
        if dir.as_os_str().is_empty() {
            return Ok(None);
        }
        if !dir.is_absolute() {
            return Err("LENVIX_EDSDK_DIR: use um caminho absoluto.".into());
        }
        return ["libEDSDK.so", "libedsdk.so", RELATIVE, "Library/x86_64/libEDSDK.so"]
            .into_iter()
            .map(|name| dir.join(name))
            .find(|path| path.is_file())
            .map(Some)
            .ok_or_else(|| format!("EDSDK: biblioteca Linux x86-64 ausente em {}", dir.display()));
    }
    Ok(documents
        .filter(|path| path.is_absolute())
        .map(|path| path.join("EDSDK_v13.21.10_Linux").join(RELATIVE))
        .filter(|path| path.is_file()))
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn linux_sdk_paths() {
    let temp = tempfile::tempdir().unwrap();
    let docs = temp.path();
    let root = docs.join("EDSDK_v13.21.10_Linux");
    let dir = root.join("EDSDK/Library/x86_64");
    let library = dir.join("libEDSDK.so");
    assert_eq!(linux_library(None, Some(docs)).unwrap(), None);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&library, []).unwrap();
    assert_eq!(linux_library(None, Some(docs)).unwrap(), Some(library.clone()));
    for folder in [&root, &root.join("EDSDK"), &dir] {
        assert_eq!(linux_library(Some(folder), None).unwrap(), Some(library.clone()));
    }
    assert_eq!(linux_library(Some(Path::new("")), Some(docs)).unwrap(), None);
    assert!(linux_library(Some(Path::new("relative")), Some(docs)).is_err());
    assert!(linux_library(Some(&docs.join("missing")), Some(docs)).is_err());
}

impl Sdk {
    pub fn library_path(&self) -> &Path {
        &self.library_path
    }

    pub fn discover() -> Result<Option<Rc<Self>>, String> {
        let configured = std::env::var_os("LENVIX_EDSDK_DIR");
        if configured.is_none() {
            #[cfg(windows)]
            let name = "EDSDK.dll";
            #[cfg(target_os = "linux")]
            let name = "libEDSDK.so";
            if let Some(path) = std::env::current_exe().ok().and_then(|exe| {
                let bin = exe.parent()?;
                if !bin.ends_with("bin") {
                    return None;
                }
                Some(bin.parent()?.join("lib/lenvix/edsdk").join(name))
            }).filter(|path| path.is_file()) {
                return Self::load(&path).map(|api| Some(Rc::new(api)));
            }
        }
        Self::discover_external(configured.as_deref().map(Path::new))
    }

    #[cfg(target_os = "linux")]
    fn discover_external(configured: Option<&Path>) -> Result<Option<Rc<Self>>, String> {
        let documents = gtk4::glib::user_special_dir(gtk4::glib::UserDirectory::Documents);
        let Some(library) = linux_library(configured, documents.as_deref())? else {
            return Ok(None);
        };
        Self::load(&library).map(|api| Some(Rc::new(api)))
    }

    #[cfg(windows)]
    fn discover_external(configured: Option<&Path>) -> Result<Option<Rc<Self>>, String> {
        let dir = if let Some(path) = configured {
            if path.as_os_str().is_empty() {
                return Ok(None);
            }
            PathBuf::from(path)
        } else {
            let Some(documents) =
                gtk4::glib::user_special_dir(gtk4::glib::UserDirectory::Documents)
            else {
                return Ok(None);
            };
            let path = documents.join("EDSDK_v13.21.10_Windows/EDSDK_64/Dll");
            if !path.join("EDSDK.dll").is_file() {
                return Ok(None);
            }
            path
        };
        if !dir.is_absolute() {
            return Err("LENVIX_EDSDK_DIR: use um caminho absoluto.".into());
        }
        Self::load(&dir.join("EDSDK.dll")).map(|api| Some(Rc::new(api)))
    }

    fn object(
        self: &Rc<Self>,
        name: &str,
        create: impl FnOnce(*mut Handle) -> u32,
    ) -> Result<Object, String> {
        let mut raw = null_mut();
        check(name, create(&mut raw))?;
        if raw.is_null() {
            return Err(format!("EDSDK {name}: referência inválida"));
        }
        Ok(Object {
            sdk: self.clone(),
            raw,
        })
    }

    pub fn poll(&self) {
        unsafe {
            (self.EdsGetEvent)();
        }
    }

    fn devices(self: &Rc<Self>) -> Result<Vec<(String, String, Object)>, String> {
        self.poll();
        let list = self.object("EdsGetCameraList", |out| unsafe {
            (self.EdsGetCameraList)(out)
        })?;
        let mut count = 0;
        check("EdsGetChildCount", unsafe {
            (self.EdsGetChildCount)(list.raw, &mut count)
        })?;
        let mut devices = Vec::new();
        for index in 0..count {
            let camera = self.object("EdsGetChildAtIndex", |out| unsafe {
                (self.EdsGetChildAtIndex)(list.raw, index as i32, out)
            })?;
            let mut info: Device = unsafe { std::mem::zeroed() };
            check("EdsGetDeviceInfo", unsafe {
                (self.EdsGetDeviceInfo)(camera.raw, &mut info)
            })?;
            devices.push((
                string(&info.model),
                format!("edsdk:{}", string(&info.port)),
                camera,
            ));
        }
        Ok(devices)
    }

    pub fn list(self: &Rc<Self>) -> Result<Vec<(String, String)>, String> {
        Ok(self
            .devices()?
            .into_iter()
            .map(|(m, p, _)| (m, p))
            .collect())
    }

    pub fn open(self: &Rc<Self>, model: &str, port: &str) -> Result<Session, String> {
        let (_, _, camera) = self
            .devices()?
            .into_iter()
            .find(|(m, p, _)| m == model && p == port)
            .ok_or_else(|| format!("EDSDK: {model} indisponível"))?;
        check("EdsOpenSession", unsafe {
            (self.EdsOpenSession)(camera.raw)
        })?;
        Ok(Session {
            camera,
            original: Cell::new(None),
            first: RefCell::new(None),
            transfers: Box::default(),
        })
    }
}

pub struct Session {
    camera: Object,
    original: Cell<Option<(u32, u32)>>,
    first: RefCell<Option<Vec<u8>>>,
    transfers: Box<std::sync::Mutex<Vec<usize>>>,
}

impl std::ops::Deref for Session {
    type Target = Sdk;
    fn deref(&self) -> &Sdk {
        &self.camera.sdk
    }
}

impl Session {
    fn get(&self, id: u32) -> Result<u32, String> {
        let mut value = 0;
        check("EdsGetPropertyData", unsafe {
            (self.EdsGetPropertyData)(self.camera.raw, id, 0, 4, &mut value)
        })?;
        Ok(value)
    }

    fn set(&self, id: u32, value: u32) -> Result<(), String> {
        check("EdsSetPropertyData", unsafe {
            (self.EdsSetPropertyData)(self.camera.raw, id, 0, 4, &value)
        })
    }

    fn choices(&self, id: u32) -> Result<Vec<u32>, String> {
        let mut desc: Descriptor = unsafe { std::mem::zeroed() };
        check("EdsGetPropertyDesc", unsafe {
            (self.EdsGetPropertyDesc)(self.camera.raw, id, &mut desc)
        })?;
        Ok(desc
            .values
            .iter()
            .take(desc.count.clamp(0, 128) as usize)
            .map(|v| *v as u32)
            .collect())
    }

    pub fn config(&self) -> Vec<CfgNode> {
        PROPERTIES
            .into_iter()
            .filter_map(|(id, name, label)| {
                let current = display(id, self.get(id).ok()?);
                let options: Vec<_> = self
                    .choices(id)
                    .ok()?
                    .into_iter()
                    .map(|v| display(id, v))
                    .collect();
                if options.is_empty() {
                    return None;
                }
                Some(CfgNode {
                    name: name.into(),
                    label: super::i18n::tr(label),
                    info: "Canon EDSDK".into(),
                    readonly: false,
                    kind: CfgKind::Radio,
                    value: Some(CfgValue::Radio { options, current }),
                    children: vec![],
                })
            })
            .collect()
    }

    pub fn apply(&self, name: &str, value: &str) -> Result<(), String> {
        let (id, _, _) = PROPERTIES
            .into_iter()
            .find(|(_, key, _)| *key == name)
            .ok_or_else(|| name.to_owned())?;
        let code = self
            .choices(id)?
            .into_iter()
            .find(|code| display(id, *code) == value)
            .ok_or_else(|| format!("EDSDK: {name}={value} indisponível"))?;
        self.set(id, code)
    }

    pub fn live(&self, on: bool) -> Result<(), String> {
        if !on {
            self.first.take();
            if let Some((mode, output)) = self.original.get() {
                self.set(OUTPUT, output)?;
                if mode == 0 {
                    self.set(MODE, mode)?
                }
                self.original.set(None);
            }
            return Ok(());
        }
        if self.original.get().is_some() {
            return Ok(());
        }
        let mode = self.get(MODE)?;
        let output = self.get(OUTPUT)?;
        self.original.set(Some((mode, output)));
        let result = (|| {
            if mode == 0 {
                self.set(MODE, 1)?
            }
            self.set(OUTPUT, output | 2)?;
            let jpeg = self.frame(Duration::from_secs(4))?;
            self.first.replace(Some(jpeg));
            Ok(())
        })();
        if result.is_err() {
            let _ = self.live(false);
        }
        result
    }

    pub fn preview(&self) -> Result<Vec<u8>, String> {
        self.first
            .take()
            .map(Ok)
            .unwrap_or_else(|| self.frame(Duration::from_millis(300)))
    }

    fn frame(&self, timeout: Duration) -> Result<Vec<u8>, String> {
        let stream = self.stream()?;
        let image = self
            .camera
            .sdk
            .object("EdsCreateEvfImageRef", |out| unsafe {
                (self.EdsCreateEvfImageRef)(stream.raw, out)
            })?;
        let start = Instant::now();
        loop {
            self.poll();
            let code = unsafe { (self.EdsDownloadEvfImage)(self.camera.raw, image.raw) };
            if matches!(code, 0xa102 | 0x81 | 0x2019) && start.elapsed() < timeout {
                std::thread::sleep(Duration::from_millis(15));
                continue;
            }
            check("EdsDownloadEvfImage", code)?;
            let bytes = self.bytes(&stream)?;
            if !bytes.starts_with(&[0xff, 0xd8]) {
                return Err("EDSDK: JPEG inválido".into());
            }
            return Ok(bytes.to_vec());
        }
    }

    fn stream(&self) -> Result<Object, String> {
        self.camera
            .sdk
            .object("EdsCreateMemoryStream", |out| unsafe {
                (self.EdsCreateMemoryStream)(0, out)
            })
    }

    fn bytes<'a>(&self, stream: &'a Object) -> Result<&'a [u8], String> {
        let mut size = 0;
        let mut ptr = null_mut();
        check("EdsGetLength", unsafe {
            (self.EdsGetLength)(stream.raw, &mut size)
        })?;
        check("EdsGetPointer", unsafe {
            (self.EdsGetPointer)(stream.raw, &mut ptr)
        })?;
        if ptr.is_null() || size == 0 || size > isize::MAX as u64 {
            return Err("EDSDK: fluxo inválido".into());
        }
        Ok(unsafe { std::slice::from_raw_parts(ptr.cast(), size as usize) })
    }

    fn pending(&self) -> Vec<Object> {
        let mut queue = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        queue
            .drain(..)
            .map(|raw| Object {
                sdk: self.camera.sdk.clone(),
                raw: raw as Handle,
            })
            .collect()
    }

    fn download(&self, item: &Object, dir: &Path) -> Result<PathBuf, String> {
        use std::io::Write;
        let mut info: Item = unsafe { std::mem::zeroed() };
        check("EdsGetDirectoryItemInfo", unsafe {
            (self.EdsGetDirectoryItemInfo)(item.raw, &mut info)
        })?;
        let name = string(&info.name);
        if name.is_empty()
            || name.contains(['/', '\\', ':'])
            || name == "."
            || name == ".."
            || info.size == 0
        {
            return Err("EDSDK: arquivo inválido".into());
        }
        let stream = self.stream()?;
        check("EdsDownload", unsafe {
            (self.EdsDownload)(item.raw, info.size, stream.raw)
        })?;
        let data = self.bytes(&stream)?;
        if data.len() as u64 != info.size {
            return Err("EDSDK: transferência incompleta".into());
        }
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        file.write_all(data).map_err(|e| e.to_string())?;
        let mut path = dir.join(&name);
        if path.exists() {
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            path = dir.join(format!("{timestamp}_{name}"));
        }
        file.persist_noclobber(&path).map_err(|e| e.to_string())?;
        check("EdsDownloadComplete", unsafe {
            (self.EdsDownloadComplete)(item.raw)
        })?;
        Ok(path)
    }

    pub fn capture(&self, dir: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let previous = self.get(SAVE_TO)?;
        let context = std::ptr::from_ref(self.transfers.as_ref())
            .cast_mut()
            .cast();
        check("EdsSetObjectEventHandler", unsafe {
            (self.EdsSetObjectEventHandler)(self.camera.raw, TRANSFER, Some(receive), context)
        })?;
        let result = (|| {
            self.set(SAVE_TO, 2)?;
            let capacity = Capacity {
                clusters: 0x7fffffff,
                sector: 4096,
                reset: 1,
            };
            check("EdsSetCapacity", unsafe {
                (self.EdsSetCapacity)(self.camera.raw, capacity)
            })?;
            let ready = Instant::now();
            while ready.elapsed() < Duration::from_millis(500) {
                self.poll();
                std::thread::sleep(Duration::from_millis(25));
            }
            if self.get(SAVE_TO)? != 2 {
                return Err("A câmera não confirmou o destino da foto no computador.".into());
            }
            let pressed = unsafe { (self.EdsSendCommand)(self.camera.raw, SHUTTER, PRESS_FULL) };
            let released = unsafe { (self.EdsSendCommand)(self.camera.raw, SHUTTER, RELEASE) };
            if let Err(error) = check("EdsSendCommand OFF", released) {
                super::log::log("WARN", &error);
            }
            check("EdsSendCommand", pressed)?;
            let mut last = None;
            let mut failure = None;
            let mut deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline {
                self.poll();
                for item in self.pending() {
                    match self.download(&item, dir) {
                        Ok(path) => last = Some(path),
                        Err(e) => {
                            unsafe {
                                (self.EdsDownloadCancel)(item.raw);
                            }
                            failure = Some(e);
                        }
                    }
                    deadline = Instant::now() + Duration::from_secs(1);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if let Some(error) = failure {
                return Err(error);
            }
            last.ok_or_else(|| "EDSDK: tempo esgotado aguardando a foto".to_owned())
        })();
        let restore = self.set(SAVE_TO, previous);
        let unregister = check("EdsSetObjectEventHandler", unsafe {
            (self.EdsSetObjectEventHandler)(self.camera.raw, TRANSFER, None, null_mut())
        });
        self.cancel_pending();
        result.and_then(|path| restore.and(unregister).map(|_| path))
    }

    fn cancel_pending(&self) {
        for item in self.pending() {
            unsafe {
                (self.EdsDownloadCancel)(item.raw);
            }
        }
    }
}

unsafe extern "system" fn receive(_: u32, item: Handle, context: Handle) -> u32 {
    if !item.is_null() && !context.is_null() {
        let queue = unsafe { &*context.cast::<std::sync::Mutex<Vec<usize>>>() };
        queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(item as usize);
    }
    0
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.live(false);
        self.cancel_pending();
        unsafe {
            (self.EdsCloseSession)(self.camera.raw);
        }
        self.cancel_pending();
    }
}

fn display(id: u32, code: u32) -> String {
    if code == 0 {
        return "Auto".into();
    }
    if id == 0x406 && code == 12 {
        return "Bulb".into();
    }
    if code % 8 == 4 {
        let half_steps: &[&str] = match id {
            0x405 => &["", "1.2", "1.8", "2.5", "3.5", "4.5", "6.7", "9.5", "13", "19", "27", "38", "54", "76"],
            0x406 => &["Auto", "Bulb", "20s", "10s", "6s", "3s", "1.5s", "0.7s", "0.3s", "1/6", "1/10", "1/20", "1/45", "1/90", "1/180", "1/350", "1/750", "1/1500", "1/3000", "1/6000"],
            _ => &[],
        };
        if let Some(value) = half_steps.get((code / 8) as usize).filter(|v| !v.is_empty()) {
            return value.to_string();
        }
    }
    let (base, values): (u32, &[&str]) = match id {
        0x402 => (
            0x48,
            &[
                "100", "125", "160", "200", "250", "320", "400", "500", "640", "800", "1000",
                "1250", "1600", "2000", "2500", "3200", "4000", "5000", "6400", "8000", "10000",
                "12800", "16000", "20000", "25600", "32000", "40000", "51200",
            ],
        ),
        0x405 => (
            8,
            &[
                "1", "1.1", "1.2", "1.4", "1.6", "1.8", "2", "2.2", "2.5", "2.8", "3.2", "3.5",
                "4", "4.5", "5", "5.6", "6.3", "7.1", "8", "9", "10", "11", "13", "14", "16", "18",
                "20", "22", "25", "29", "32", "36", "40", "45", "51", "57", "64",
            ],
        ),
        _ => (
            0x10,
            &[
                "30s", "25s", "20s", "15s", "13s", "10s", "8s", "6s", "5s", "4s", "3.2s", "2.5s",
                "2s", "1.6s", "1.3s", "1s", "0.8s", "0.6s", "0.5s", "0.4s", "0.3s", "1/4", "1/5",
                "1/6", "1/8", "1/10", "1/13", "1/15", "1/20", "1/25", "1/30", "1/40", "1/50",
                "1/60", "1/80", "1/100", "1/125", "1/160", "1/200", "1/250", "1/320", "1/400",
                "1/500", "1/640", "1/800", "1/1000", "1/1250", "1/1600", "1/2000", "1/2500",
                "1/3200", "1/4000", "1/5000", "1/6400", "1/8000",
            ],
        ),
    };
    if let Some(delta) = code.checked_sub(base)
        && let Some(step) = [0, 3, 5].iter().position(|n| *n == delta % 8)
        && let Some(value) = values.get(delta as usize / 8 * 3 + step)
    {
        return value.to_string();
    }
    format!("0x{code:X}")
}

#[test]
fn canon_half_stops() {
    assert_eq!(display(0x405, 0x24), "3.5");
    assert_eq!(display(0x406, 0x6c), "1/90");
}
