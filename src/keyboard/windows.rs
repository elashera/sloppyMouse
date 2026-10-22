//! Raw Input device identity only: RID_HEADER, never RID_INPUT or key payloads.
use super::{Gate, emit};
use crate::{config::Keyboard, inventory};
use anyhow::{Result, bail, ensure};
use hidapi::HidApi;
use std::{
    cell::RefCell,
    collections::HashSet,
    mem::size_of,
    ptr,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::*, WindowsAndMessaging::*},
};

thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }
struct State {
    binding: Keyboard,
    api: HidApi,
    handles: HashSet<usize>,
    gate: Gate,
    start: Instant,
    failure: Option<String>,
}
impl State {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn send(&mut self, event: &str) {
        if let Err(error) = emit(&self.binding, "raw_input_header", event, self.now()) {
            self.failure = Some(error.to_string());
        }
    }
    fn refresh(&mut self) -> Result<()> {
        // Fail closed before any fallible refresh so removed handles cannot remain authorized.
        self.handles.clear();
        self.api.refresh_devices()?;
        let matches: Vec<_> = inventory::enumerate(&self.api, true)
            .into_iter()
            .filter(|d| self.binding.selector.matches(d))
            .collect();
        if matches.len() == 1 {
            let mut count = 0;
            ensure!(
                unsafe {
                    GetRawInputDeviceList(
                        ptr::null_mut(),
                        &mut count,
                        size_of::<RAWINPUTDEVICELIST>() as u32,
                    )
                } != u32::MAX,
                "cannot enumerate Raw Input devices"
            );
            ensure!(count <= 4096, "unexpected Raw Input device count");
            let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
            let n = unsafe {
                GetRawInputDeviceList(
                    list.as_mut_ptr(),
                    &mut count,
                    size_of::<RAWINPUTDEVICELIST>() as u32,
                )
            };
            ensure!(
                n != u32::MAX && n as usize <= list.len(),
                "Raw Input device list changed; restart observer"
            );
            for entry in list
                .iter()
                .take(n as usize)
                .filter(|d| d.dwType == RIM_TYPEKEYBOARD)
            {
                if raw_path(entry.hDevice).is_some_and(|p| p.eq_ignore_ascii_case(&matches[0].path))
                {
                    self.handles.insert(entry.hDevice as usize);
                }
            }
        }
        if let Some(event) = self.gate.presence(self.now(), self.handles.len() == 1) {
            self.send(event);
        }
        Ok(())
    }
}
fn raw_path(device: HANDLE) -> Option<String> {
    let mut count = 0;
    if unsafe { GetRawInputDeviceInfoW(device, RIDI_DEVICENAME, ptr::null_mut(), &mut count) }
        == u32::MAX
        || count == 0
        || count > 32768
    {
        return None;
    }
    let mut path = vec![0u16; count as usize + 1];
    if unsafe {
        GetRawInputDeviceInfoW(
            device,
            RIDI_DEVICENAME,
            path.as_mut_ptr().cast(),
            &mut count,
        )
    } == u32::MAX
    {
        return None;
    }
    let end = path.iter().position(|c| *c == 0)?;
    String::from_utf16(&path[..end]).ok()
}
unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    STATE.with(|cell| {
        let mut borrowed = cell.borrow_mut();
        let Some(state) = borrowed.as_mut() else {
            return;
        };
        match message {
            WM_INPUT => {
                // The OS copies only the header. We never request/decode RAWKEYBOARD.
                let mut header = RAWINPUTHEADER::default();
                let mut size = size_of::<RAWINPUTHEADER>() as u32;
                let read = unsafe {
                    GetRawInputData(
                        l as HRAWINPUT,
                        RID_HEADER,
                        (&mut header as *mut RAWINPUTHEADER).cast(),
                        &mut size,
                        size_of::<RAWINPUTHEADER>() as u32,
                    )
                };
                if read == size_of::<RAWINPUTHEADER>() as u32
                    && header.dwType == RIM_TYPEKEYBOARD
                    && state.handles.len() == 1
                    && state.handles.contains(&(header.hDevice as usize))
                    && state.gate.activity(state.now())
                {
                    state.send("activity");
                }
            }
            WM_INPUT_DEVICE_CHANGE => {
                if let Err(e) = state.refresh() {
                    state.failure = Some(format!("device refresh failed: {e:#}"));
                }
            }
            WM_POWERBROADCAST => state.gate.discontinuity(state.now()),
            _ => (),
        }
    });
    // Required WM_INPUT cleanup; no NOLEGACY, suppression, consumption or injection.
    unsafe { DefWindowProcW(window, message, w, l) }
}

pub fn observe(binding: &Keyboard, duration: Duration) -> Result<()> {
    let mut state = State {
        binding: binding.clone(),
        api: HidApi::new()?,
        handles: HashSet::new(),
        gate: Gate::default(),
        start: Instant::now(),
        failure: None,
    };
    state.refresh()?;
    let class: Vec<u16> = "SloppyMouseDiagnosticObserver\0".encode_utf16().collect();
    let module = unsafe { GetModuleHandleW(ptr::null()) };
    let descriptor = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: module,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    ensure!(
        unsafe { RegisterClassW(&descriptor) } != 0,
        "cannot register observer window: {}",
        std::io::Error::last_os_error()
    );
    // Hidden top-level window receives power notifications; never shown or focused.
    let window = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            module,
            ptr::null(),
        )
    };
    if window.is_null() {
        unsafe { UnregisterClassW(class.as_ptr(), module) };
        bail!("cannot create hidden observer window");
    }
    STATE.with(|s| *s.borrow_mut() = Some(state));
    let registration = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 6,
        dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
        hwndTarget: window,
    };
    let registered =
        unsafe { RegisterRawInputDevices(&registration, 1, size_of::<RAWINPUTDEVICE>() as u32) };
    let result = if registered == 0 {
        Err(anyhow::anyhow!(
            "Raw Input registration failed: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        eprintln!(
            "Diagnostic observer: keyboard headers only; 2s quarantine, at most 1 event/s; automatic switching disabled. Secure desktop/session boundaries are not bypassed."
        );
        let mut tick = SystemTime::now();
        loop {
            let stop = STATE.with(|s| {
                let mut s = s.borrow_mut();
                let state = s.as_mut().expect("observer state installed");
                let now = SystemTime::now();
                if now
                    .duration_since(tick)
                    .map_or(true, |d| d > Duration::from_secs(2))
                {
                    state.gate.discontinuity(state.now());
                }
                tick = now;
                state.start.elapsed() >= duration || state.failure.is_some()
            });
            if stop {
                break;
            }
            let mut message = MSG::default();
            // Bound each batch so a busy queue cannot starve deadline checks.
            for _ in 0..128 {
                if unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } == 0 {
                    break;
                }
                unsafe { DispatchMessageW(&message) };
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        STATE.with(|s| {
            match &s
                .borrow()
                .as_ref()
                .expect("observer state installed")
                .failure
            {
                Some(e) => Err(anyhow::anyhow!(e.clone())),
                None => Ok(()),
            }
        })
    };
    let removal = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 6,
        dwFlags: RIDEV_REMOVE,
        hwndTarget: ptr::null_mut(),
    };
    unsafe {
        RegisterRawInputDevices(&removal, 1, size_of::<RAWINPUTDEVICE>() as u32);
        DestroyWindow(window);
        UnregisterClassW(class.as_ptr(), module);
    }
    STATE.with(|s| *s.borrow_mut() = None);
    result
}
