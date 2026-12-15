use crate::{core::i18n::tr, gui::UiAction};
use crossbeam_channel::Sender;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 1;

pub struct LenvixTray {
    pub webcam: Arc<AtomicBool>,
    pub ready: Arc<AtomicBool>,
    worker: RefCell<Option<(usize, JoinHandle<()>)>>,
}

struct State {
    actions: Sender<UiAction>,
    webcam: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    restart: u32,
}

impl LenvixTray {
    pub fn spawn(actions: Sender<UiAction>, initial: bool) -> Self {
        let webcam = Arc::new(AtomicBool::new(initial));
        let ready = Arc::new(AtomicBool::new(false));
        let state = State {
            actions,
            webcam: webcam.clone(),
            ready: ready.clone(),
            restart: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || unsafe {
                let instance = GetModuleHandleW(null());
                let class = WNDCLASSW {
                    hInstance: instance,
                    lpszClassName: w!("LenvixTrayWindow"),
                    lpfnWndProc: Some(callback),
                    ..Default::default()
                };
                if RegisterClassW(&class) == 0 {
                    return;
                }
                let hwnd = CreateWindowExW(
                    0,
                    class.lpszClassName,
                    w!("Lenvix"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                if hwnd.is_null() {
                    return;
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, std::ptr::from_ref(&state) as isize);
                if tx.send(hwnd as usize).is_err() {
                    DestroyWindow(hwnd);
                    return;
                }
                state.add(hwnd);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                state.ready.store(false, Ordering::Release);
                UnregisterClassW(class.lpszClassName, instance);
            })
            .ok()
            .and_then(|thread| rx.recv().ok().map(|hwnd| (hwnd, thread)));
        if worker.is_none() {
            crate::core::log::log("WARN", "Bandeja do Windows indisponível");
        }
        Self {
            webcam,
            ready,
            worker: RefCell::new(worker),
        }
    }

    pub fn stop(&self) {
        if let Some((hwnd, thread)) = self.worker.borrow_mut().take() {
            unsafe {
                PostMessageW(hwnd as HWND, WM_CANCELMODE, 0, 0);
                PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
            }
            let _ = thread.join();
        }
    }
}

fn icon(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut tip = [0u16; 128];
    for (slot, unit) in tip.iter_mut().zip("Lenvix".encode_utf16()) {
        *slot = unit;
    }
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: CALLBACK,
        hIcon: unsafe { LoadIconW(GetModuleHandleW(null()), 1usize as *const u16) },
        szTip: tip,
        ..Default::default()
    }
}

impl State {
    fn add(&self, hwnd: HWND) {
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &icon(hwnd)) != 0 };
        self.ready.store(added, Ordering::Release);
        if !added {
            crate::core::log::log("WARN", "Falha ao registrar o ícone na bandeja");
            let _ = self.actions.send(UiAction::ShowWindow);
        }
    }

    fn menu(&self, hwnd: HWND) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let enabled = self.webcam.load(Ordering::Relaxed);
            for (id, label) in [(1, "Show window"), (2, "Virtual webcam"), (3, "Quit")] {
                let text: Vec<_> = tr(label).encode_utf16().chain([0]).collect();
                let flags = if id == 2 && enabled {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                AppendMenuW(menu, flags, id, text.as_ptr());
            }
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                null(),
            );
            DestroyMenu(menu);
            PostMessageW(hwnd, WM_NULL, 0, 0);
            let action = match choice {
                1 => UiAction::ShowWindow,
                2 => UiAction::SetWebcam(!enabled),
                3 => UiAction::Quit,
                _ => return,
            };
            let _ = self.actions.send(action);
        }
    }
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        if let Some(state) = state.as_ref() {
            if msg == CALLBACK {
                match lp as u32 {
                    WM_LBUTTONUP => {
                        let _ = state.actions.send(UiAction::ShowWindow);
                    }
                    WM_RBUTTONUP => state.menu(hwnd),
                    _ => {}
                }
                return 0;
            }
            if state.restart != 0 && msg == state.restart {
                state.add(hwnd);
                return 0;
            }
            if msg == WM_DESTROY {
                Shell_NotifyIconW(NIM_DELETE, &icon(hwnd));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
                return 0;
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
