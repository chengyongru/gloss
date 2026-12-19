use crate::diagnostics;
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    mem::size_of,
    ptr, slice,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use uiautomation::{
    UIAutomation, UIElement,
    controls::ControlType,
    patterns::{UITextPattern, UITextRange, UIValuePattern},
    types::Point as UiPoint,
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ACCESS_DENIED, GlobalFree, HANDLE, HGLOBAL, HWND, POINT,
            RPC_E_CHANGED_MODE,
        },
        Graphics::Gdi::{DeleteEnhMetaFile, DeleteObject, HENHMETAFILE, HGDIOBJ},
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, SAFEARRAY},
            DataExchange::{
                CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
                GetClipboardFormatNameW, GetClipboardSequenceNumber, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{
                GMEM_MOVEABLE, GLOBAL_ALLOC_FLAGS, GlobalAlloc, GlobalLock, GlobalSize,
                GlobalUnlock,
            },
            Ole::{
                CF_BITMAP, CF_DIB, CF_DIBV5, CF_ENHMETAFILE, CF_HDROP, CF_PALETTE, CF_UNICODETEXT,
                CLIPBOARD_FORMAT, OleDuplicateData, SafeArrayAccessData, SafeArrayDestroy,
                SafeArrayGetDim, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
            },
            Threading::{
                AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::{
            Accessibility::IUIAutomationTextRange,
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
                KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
                VIRTUAL_KEY, VK_C, VK_CONTROL, VK_INSERT, VK_LCONTROL, VK_LWIN, VK_MENU, VK_RWIN,
                VK_SHIFT, VK_V,
            },
            WindowsAndMessaging::{
                GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow,
                IsWindow, SetForegroundWindow,
            },
        },
    },
    core::{PCWSTR, PWSTR},
};

const MAX_ANCESTOR_DEPTH: usize = 6;
const MODIFIER_RELEASE_ATTEMPTS: usize = 150;
const MODIFIER_RELEASE_DELAY: Duration = Duration::from_millis(8);
const CLIPBOARD_POLL_TIMEOUT_PRIMARY: Duration = Duration::from_millis(260);
const CLIPBOARD_POLL_TIMEOUT_FALLBACK: Duration = Duration::from_millis(150);
const CLIPBOARD_POLL_INTERVAL: Duration = Duration::from_millis(8);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SelectionEditability {
    ReadOnly,
    Editable,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl SelectionRect {
    pub fn center_x(self) -> f64 {
        self.left + self.width / 2.0
    }

    pub fn bottom(self) -> f64 {
        self.top + self.height
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionCapture {
    pub text: String,
    pub anchor: Option<SelectionRect>,
    pub editability: SelectionEditability,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_app: Option<String>,
    #[serde(skip)]
    pub target_hwnd: isize,
}

struct UiaProbe {
    capture: Option<SelectionCapture>,
    editability: SelectionEditability,
}

struct ComGuard {
    should_uninitialize: bool,
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninitialize {
            // SAFETY: this balances the successful CoInitializeEx call on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

struct ClipboardOpenGuard;

impl Drop for ClipboardOpenGuard {
    fn drop(&mut self) {
        // SAFETY: this balances the successful OpenClipboard call on this thread.
        let _ = unsafe { CloseClipboard() };
    }
}

struct ClipboardFormat {
    format: u32,
    handle: HANDLE,
}

fn free_clipboard_handle(format: u32, handle: HANDLE) {
    if handle.is_invalid() {
        return;
    }
    unsafe {
        if format == u32::from(CF_BITMAP.0) || format == u32::from(CF_PALETTE.0) {
            let _ = DeleteObject(HGDIOBJ(handle.0));
        } else if format == u32::from(CF_ENHMETAFILE.0) {
            let _ = DeleteEnhMetaFile(Some(HENHMETAFILE(handle.0)));
        } else {
            let _ = GlobalFree(Some(HGLOBAL(handle.0)));
        }
    }
}

fn should_preserve_format(format: u32) -> bool {
    if format == u32::from(CF_UNICODETEXT.0)
        || format == u32::from(CF_HDROP.0)
        || format == u32::from(CF_DIBV5.0)
        || format == u32::from(CF_DIB.0)
    {
        return true;
    }
    if format >= 0xC000 {
        let mut buf = [0u16; 128];
        let len = unsafe { GetClipboardFormatNameW(format, &mut buf) };
        if len > 0 {
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            return matches!(
                name.as_str(),
                "HTML Format" | "Rich Text Format" | "PNG" | "image/png"
            );
        }
    }
    false
}

fn register_format(name: &str) -> Option<u32> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let id = unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) };
    (id != 0).then_some(id)
}

fn alloc_global_bytes(bytes: &[u8]) -> Option<HANDLE> {
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }.ok()?;
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return None;
    }
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hglobal);
    }
    Some(HANDLE(hglobal.0))
}

fn set_clipboard_history_exclusion_markers() {
    let zero_dword = 0u32.to_ne_bytes();
    for name in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "CanIncludeInClipboardHistory",
    ] {
        if let Some(fmt) = register_format(name)
            && let Some(handle) = alloc_global_bytes(&zero_dword)
        {
            if unsafe { SetClipboardData(fmt, Some(handle)) }.is_err() {
                free_clipboard_handle(fmt, handle);
            }
        }
    }
}

struct ClipboardSnapshot {
    owner: isize,
    formats: Vec<ClipboardFormat>,
    restored: bool,
}

impl ClipboardSnapshot {
    fn capture(owner: isize) -> Result<Self, String> {
        let _clipboard = open_clipboard(None)
            .ok_or_else(|| "Could not open the clipboard for preservation.".to_owned())?;
        let mut formats = Vec::new();
        let mut current = 0;
        loop {
            let format = unsafe { EnumClipboardFormats(current) };
            if format == 0 {
                break;
            }
            current = format;
            if !should_preserve_format(format) {
                continue;
            }
            let Ok(source) = (unsafe { GetClipboardData(format) }) else {
                continue;
            };
            let duplicate = unsafe {
                OleDuplicateData(
                    source,
                    CLIPBOARD_FORMAT(format as u16),
                    GLOBAL_ALLOC_FLAGS(0),
                )
            };
            if !duplicate.is_invalid() {
                formats.push(ClipboardFormat {
                    format,
                    handle: duplicate,
                });
            }
        }
        Ok(Self {
            owner,
            formats,
            restored: false,
        })
    }

    fn restore(&mut self) -> Result<(), String> {
        if self.restored {
            return Ok(());
        }
        let owner = HWND(self.owner as *mut c_void);
        let _clipboard = open_clipboard(Some(owner))
            .ok_or_else(|| "Could not reopen the clipboard for restoration.".to_owned())?;
        unsafe { EmptyClipboard() }
            .map_err(|error| format!("Could not clear the temporary clipboard: {error}"))?;

        let mut failed = 0;
        for item in &mut self.formats {
            if item.handle.is_invalid() {
                continue;
            }
            if unsafe { SetClipboardData(item.format, Some(item.handle)) }.is_ok() {
                item.handle = HANDLE::default();
            } else {
                failed += 1;
            }
        }
        set_clipboard_history_exclusion_markers();
        self.restored = true;
        if failed == 0 {
            Ok(())
        } else {
            Err(format!("Could not restore {failed} clipboard format(s)."))
        }
    }
}

impl Drop for ClipboardSnapshot {
    fn drop(&mut self) {
        if !self.restored {
            let _ = self.restore();
        }
        for item in &mut self.formats {
            if !item.handle.is_invalid() {
                free_clipboard_handle(item.format, item.handle);
                item.handle = HANDLE::default();
            }
        }
    }
}

struct SafeArrayGuard(*mut SAFEARRAY);

impl Drop for SafeArrayGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { SafeArrayDestroy(self.0) };
        }
    }
}

struct SafeArrayAccessGuard(*mut SAFEARRAY);

impl Drop for SafeArrayAccessGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { SafeArrayUnaccessData(self.0) };
        }
    }
}

/// Reliably write UTF-16 text to the Windows clipboard with lock retries.
pub fn write_clipboard_text(text: &str, owner: isize) -> Result<(), String> {
    let owner_hwnd = (owner != 0).then_some(HWND(owner as *mut c_void));
    let _clipboard = open_clipboard(owner_hwnd)
        .ok_or_else(|| "Windows clipboard is busy. Please try copying again.".to_owned())?;
    unsafe { EmptyClipboard() }
        .map_err(|error| format!("Could not clear the clipboard: {error}"))?;

    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let byte_len = wide.len() * size_of::<u16>();
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) }
        .map_err(|error| format!("Could not allocate clipboard memory: {error}"))?;
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return Err("Could not lock clipboard memory.".to_owned());
    }
    unsafe {
        ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
        let _ = GlobalUnlock(hglobal);
    }

    if let Err(error) =
        unsafe { SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(hglobal.0))) }
    {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return Err(format!("Could not copy text to clipboard: {error}"));
    }
    Ok(())
}

/// Write `text` to clipboard, restore focus to `target_hwnd`, and synthesize `Ctrl+V`
/// so the user's selected draft is replaced cleanly in place.
pub fn paste_text_to_window(target_hwnd: isize, text: &str, owner: isize) -> Result<(), String> {
    write_clipboard_text(text, owner)?;
    if target_hwnd == 0 {
        return Ok(());
    }
    let target = HWND(target_hwnd as *mut c_void);
    if !unsafe { IsWindow(Some(target)) }.as_bool() || unsafe { IsHungAppWindow(target) }.as_bool()
    {
        return Ok(());
    }

    unsafe {
        let fg = GetForegroundWindow();
        let fg_thread = if !fg.0.is_null() && !IsHungAppWindow(fg).as_bool() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let target_thread = GetWindowThreadProcessId(target, None);
        let our_thread = GetCurrentThreadId();
        let attach_fg = fg_thread != 0
            && fg_thread != our_thread
            && AttachThreadInput(fg_thread, our_thread, true).as_bool();
        let attach_target = target_thread != 0
            && target_thread != our_thread
            && target_thread != fg_thread
            && AttachThreadInput(target_thread, our_thread, true).as_bool();
        let _ = SetForegroundWindow(target);
        if attach_target {
            let _ = AttachThreadInput(target_thread, our_thread, false);
        }
        if attach_fg {
            let _ = AttachThreadInput(fg_thread, our_thread, false);
        }
    }

    thread::sleep(Duration::from_millis(55));
    if unsafe { GetForegroundWindow() } != target {
        return Ok(());
    }

    let inputs = ctrl_v_inputs();
    let _ = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    Ok(())
}

pub fn capture_selected_text(
    clipboard_owner: isize,
    cancelled: &AtomicBool,
) -> Result<SelectionCapture, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Selection capture was cancelled.".to_owned());
    }
    let target = unsafe { GetForegroundWindow() };
    if target.0.is_null() {
        return Err("Couldn't find the app containing the selection.".to_owned());
    }
    if clipboard_owner != 0 && target.0 as isize == clipboard_owner {
        return Err("Select text in another app, or type directly below.".to_owned());
    }

    let target_pid = window_process_id(target);
    let source_app = process_executable_name(target_pid);
    let target_hwnd = target.0 as isize;

    let probe = capture_with_uia(target_pid, source_app.as_deref(), target_hwnd)
        .unwrap_or(UiaProbe {
            capture: None,
            editability: SelectionEditability::Unknown,
        });

    if let Some(selection) = probe.capture.as_ref()
        && !needs_copy_fallback(&selection.text)
    {
        return Ok(selection.clone());
    }

    if cancelled.load(Ordering::Acquire) {
        return Err("Selection capture timed out.".to_owned());
    }

    let uia_anchor = probe.capture.as_ref().and_then(|capture| capture.anchor);
    let editability = resolve_editability(probe.editability, source_app.as_deref());
    match capture_with_copy_shortcut(
        target,
        source_app.as_deref(),
        clipboard_owner,
        uia_anchor,
        editability,
        target_hwnd,
        cancelled,
    )? {
        Some(capture) => Ok(capture),
        None => probe.capture.ok_or_else(|| {
            if is_process_elevated(target_pid) {
                "Elevated app blocks capture — type or paste text here.".to_owned()
            } else {
                "No selection found — type or paste text here.".to_owned()
            }
        }),
    }
}

fn resolve_editability(
    detected: SelectionEditability,
    source_app: Option<&str>,
) -> SelectionEditability {
    if let Some(app) = source_app
        && is_readonly_reader_app(app)
    {
        return SelectionEditability::ReadOnly;
    }
    detected
}

fn is_readonly_reader_app(app: &str) -> bool {
    matches!(
        app,
        "acrobat.exe" | "acrord32.exe" | "foxitpdfreader.exe" | "sumatrapdf.exe" | "zotero.exe"
    )
}

fn needs_copy_fallback(text: &str) -> bool {
    text.chars()
        .any(|character| matches!(character, '\u{fffc}' | '\u{fffd}'))
}

fn window_process_id(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

fn process_executable_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len)
    }
    .is_ok();
    let _ = unsafe { CloseHandle(handle) };
    if !ok || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buffer[..len as usize]);
    full.rsplit(['\\', '/']).next().map(|name| name.to_ascii_lowercase())
}

fn is_process_elevated(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => {
            let _ = unsafe { CloseHandle(handle) };
            false
        }
        Err(error) => error.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

fn is_terminal_app(app: Option<&str>) -> bool {
    let Some(name) = app else {
        return false;
    };
    matches!(
        name,
        "windowsterminal.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "conhost.exe"
            | "mintty.exe"
            | "wezterm-gui.exe"
            | "alacritty.exe"
            | "hyper.exe"
            | "tabby.exe"
            | "kitty.exe"
    )
}

fn probe_element_editability(element: &UIElement) -> SelectionEditability {
    if let Ok(value_pattern) = element.get_pattern::<UIValuePattern>()
        && let Ok(read_only) = value_pattern.is_readonly()
    {
        return if read_only {
            SelectionEditability::ReadOnly
        } else {
            SelectionEditability::Editable
        };
    }
    if let Ok(control_type) = element.get_control_type() {
        match control_type {
            ControlType::Edit => return SelectionEditability::Editable,
            ControlType::Text | ControlType::Hyperlink => return SelectionEditability::ReadOnly,
            _ => {}
        }
    }
    SelectionEditability::Unknown
}

fn capture_with_uia(
    target_pid: u32,
    source_app: Option<&str>,
    target_hwnd: isize,
) -> Result<UiaProbe, String> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let should_uninitialize = if hr.is_ok() {
        true
    } else if hr == RPC_E_CHANGED_MODE {
        false
    } else {
        return Err(format!("Could not initialize Windows UI Automation: {hr:?}"));
    };
    let _com = ComGuard { should_uninitialize };

    let automation = UIAutomation::new_direct()
        .map_err(|error| format!("Could not start Windows UI Automation: {error}"))?;
    let walker = automation
        .get_raw_view_walker()
        .map_err(|error| format!("Could not inspect the accessibility tree: {error}"))?;

    let mut editability = SelectionEditability::Unknown;

    if let Ok(focused) = automation.get_focused_element() {
        editability = resolve_editability(probe_element_editability(&focused), source_app);
        if let Some(mut capture) = capture_from_ancestor_chain(focused, &walker, target_pid)? {
            capture.editability = if capture.editability != SelectionEditability::Unknown {
                resolve_editability(capture.editability, source_app)
            } else {
                editability
            };
            capture.source_app = source_app.map(ToOwned::to_owned);
            capture.target_hwnd = target_hwnd;
            return Ok(UiaProbe {
                editability: capture.editability,
                capture: Some(capture),
            });
        }
    }

    if let Some(element) = element_at_cursor(&automation) {
        let same_app = target_pid == 0
            || element
                .get_process_id()
                .map(|pid| pid as u32 == target_pid)
                .unwrap_or(false);
        if same_app {
            if editability == SelectionEditability::Unknown {
                editability = resolve_editability(probe_element_editability(&element), source_app);
            }
            if let Some(mut capture) = capture_from_ancestor_chain(element, &walker, target_pid)? {
                capture.editability = if capture.editability != SelectionEditability::Unknown {
                    resolve_editability(capture.editability, source_app)
                } else {
                    editability
                };
                capture.source_app = source_app.map(ToOwned::to_owned);
                capture.target_hwnd = target_hwnd;
                return Ok(UiaProbe {
                    editability: capture.editability,
                    capture: Some(capture),
                });
            }
        }
    }

    Ok(UiaProbe {
        capture: None,
        editability,
    })
}

fn capture_from_ancestor_chain(
    mut element: UIElement,
    walker: &uiautomation::UITreeWalker,
    target_pid: u32,
) -> Result<Option<SelectionCapture>, String> {
    let mut best: Option<SelectionCapture> = None;
    for depth in 0..=MAX_ANCESTOR_DEPTH {
        if target_pid != 0
            && let Ok(pid) = element.get_process_id()
            && pid as u32 != target_pid
        {
            break;
        }
        if let Some(capture) = capture_from_element(&element)? {
            let is_clean = !needs_copy_fallback(&capture.text);
            let should_take = match &best {
                None => true,
                Some(prev) => {
                    let prev_clean = !needs_copy_fallback(&prev.text);
                    (is_clean && !prev_clean)
                        || (is_clean == prev_clean && capture.text.len() > prev.text.len())
                }
            };
            if should_take {
                best = Some(capture);
                if is_clean {
                    break;
                }
            }
        }
        if depth == MAX_ANCESTOR_DEPTH {
            break;
        }
        element = match walker.get_parent(&element) {
            Ok(parent) => parent,
            Err(_) => break,
        };
    }
    Ok(best)
}

fn element_at_cursor(automation: &UIAutomation) -> Option<UIElement> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    automation
        .element_from_point(UiPoint::new(point.x, point.y))
        .ok()
}

fn capture_with_copy_shortcut(
    target: HWND,
    source_app: Option<&str>,
    clipboard_owner: isize,
    preserved_anchor: Option<SelectionRect>,
    editability: SelectionEditability,
    target_hwnd: isize,
    cancelled: &AtomicBool,
) -> Result<Option<SelectionCapture>, String> {
    if clipboard_owner == 0 {
        return Err("The Gloss window is unavailable for clipboard capture.".to_owned());
    }

    wait_for_modifiers_release(cancelled)?;
    if cancelled.load(Ordering::Acquire) || unsafe { GetForegroundWindow() } != target {
        return Ok(None);
    }

    let mut snapshot = ClipboardSnapshot::capture(clipboard_owner)?;
    let prefer_ctrl_insert = is_terminal_app(source_app);

    let first_attempt = if prefer_ctrl_insert {
        CopyChord::CtrlInsert
    } else {
        CopyChord::CtrlC
    };
    let mut text = try_copy_chord(
        target,
        first_attempt,
        CLIPBOARD_POLL_TIMEOUT_PRIMARY,
        cancelled,
    )?;

    if text.is_none()
        && !prefer_ctrl_insert
        && !cancelled.load(Ordering::Acquire)
        && unsafe { GetForegroundWindow() } == target
    {
        text = try_copy_chord(
            target,
            CopyChord::CtrlInsert,
            CLIPBOARD_POLL_TIMEOUT_FALLBACK,
            cancelled,
        )?;
    }

    if let Err(restore_err) = snapshot.restore() {
        diagnostics::record(format!("clipboard restore warning: {restore_err}"));
    }

    Ok(text
        .filter(|value| !value.trim().is_empty())
        .map(|text| SelectionCapture {
            text,
            anchor: preserved_anchor,
            editability,
            source_app: source_app.map(ToOwned::to_owned),
            target_hwnd,
        }))
}

#[derive(Clone, Copy)]
enum CopyChord {
    CtrlC,
    CtrlInsert,
}

fn try_copy_chord(
    target: HWND,
    chord: CopyChord,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<Option<String>, String> {
    if cancelled.load(Ordering::Acquire) || unsafe { GetForegroundWindow() } != target {
        return Ok(None);
    }
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let inputs = match chord {
        CopyChord::CtrlC => ctrl_c_inputs(),
        CopyChord::CtrlInsert => ctrl_insert_inputs(),
    };
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err("Windows blocked the fallback copy shortcut.".to_owned());
    }

    let deadline = Instant::now() + timeout;
    let mut sequence_changed = false;
    while Instant::now() < deadline {
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        thread::sleep(CLIPBOARD_POLL_INTERVAL);
        if unsafe { GetClipboardSequenceNumber() } != sequence {
            sequence_changed = true;
        }
        if sequence_changed
            && let Some(value) = clipboard_text()
            && !value.is_empty()
        {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn wait_for_modifiers_release(cancelled: &AtomicBool) -> Result<(), String> {
    for _ in 0..MODIFIER_RELEASE_ATTEMPTS {
        if cancelled.load(Ordering::Acquire) {
            return Err("Selection capture timed out.".to_owned());
        }
        if modifiers_released() {
            return Ok(());
        }
        thread::sleep(MODIFIER_RELEASE_DELAY);
    }
    if !modifiers_released() {
        return Err("Release the shortcut keys, then try again.".to_owned());
    }
    Ok(())
}

fn modifiers_released() -> bool {
    [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .into_iter()
        .all(|modifier| unsafe { GetAsyncKeyState(i32::from(modifier.0)) } >= 0)
}

fn ctrl_c_inputs() -> [INPUT; 4] {
    [
        key_input(VK_LCONTROL, false, false),
        key_input(VK_C, false, false),
        key_input(VK_C, true, false),
        key_input(VK_LCONTROL, true, false),
    ]
}

fn ctrl_v_inputs() -> [INPUT; 4] {
    [
        key_input(VK_LCONTROL, false, false),
        key_input(VK_V, false, false),
        key_input(VK_V, true, false),
        key_input(VK_LCONTROL, true, false),
    ]
}

fn ctrl_insert_inputs() -> [INPUT; 4] {
    [
        key_input(VK_LCONTROL, false, false),
        key_input(VK_INSERT, false, true),
        key_input(VK_INSERT, true, true),
        key_input(VK_LCONTROL, true, false),
    ]
}

fn key_input(key: VIRTUAL_KEY, released: bool, extended: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(u32::from(key.0), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if released {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn clipboard_text() -> Option<String> {
    let _clipboard = open_clipboard(None)?;
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT.0.into()) }.ok()?;
    let global = HGLOBAL(handle.0);
    let byte_len = unsafe { GlobalSize(global) };
    if byte_len < size_of::<u16>() {
        return None;
    }
    let data = unsafe { GlobalLock(global) };
    if data.is_null() {
        return None;
    }
    let units = unsafe { slice::from_raw_parts(data.cast::<u16>(), byte_len / size_of::<u16>()) };
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    let text = String::from_utf16_lossy(&units[..end]);
    let _ = unsafe { GlobalUnlock(global) };
    Some(text)
}

fn open_clipboard(owner: Option<HWND>) -> Option<ClipboardOpenGuard> {
    for _ in 0..25 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return Some(ClipboardOpenGuard);
        }
        thread::sleep(Duration::from_millis(12));
    }
    None
}

fn union_rects(rects: &[SelectionRect]) -> Option<SelectionRect> {
    let first = *rects.first()?;
    let mut min_left = first.left;
    let mut min_top = first.top;
    let mut max_right = first.left + first.width;
    let mut max_bottom = first.top + first.height;
    for rect in rects.iter().skip(1) {
        min_left = min_left.min(rect.left);
        min_top = min_top.min(rect.top);
        max_right = max_right.max(rect.left + rect.width);
        max_bottom = max_bottom.max(rect.top + rect.height);
    }
    Some(SelectionRect {
        left: min_left,
        top: min_top,
        width: (max_right - min_left).max(1.0),
        height: (max_bottom - min_top).max(1.0),
    })
}

fn capture_from_element(element: &UIElement) -> Result<Option<SelectionCapture>, String> {
    let pattern = match element.get_pattern::<UITextPattern>() {
        Ok(pattern) => pattern,
        Err(_) => return Ok(None),
    };
    let ranges = match pattern.get_selection() {
        Ok(ranges) => ranges,
        Err(_) => return Ok(None),
    };

    for range in ranges {
        let text = match range.get_text(-1) {
            Ok(text) => text,
            Err(_) => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        return Ok(Some(SelectionCapture {
            text,
            anchor: selection_rectangles(&range)
                .ok()
                .and_then(|rects| union_rects(&rects)),
            editability: probe_element_editability(element),
            source_app: None,
            target_hwnd: 0,
        }));
    }
    Ok(None)
}

fn selection_rectangles(range: &UITextRange) -> Result<Vec<SelectionRect>, String> {
    let raw: &IUIAutomationTextRange = range.as_ref();
    let array = unsafe { raw.GetBoundingRectangles() }
        .map_err(|error| format!("Could not read the selection bounds: {error}"))?;
    if array.is_null() {
        return Ok(Vec::new());
    }
    let _array = SafeArrayGuard(array);

    if unsafe { SafeArrayGetDim(array) } != 1 {
        return Ok(Vec::new());
    }
    let lower = unsafe { SafeArrayGetLBound(array, 1) }
        .map_err(|error| format!("Could not read the selection bounds: {error}"))?;
    let upper = unsafe { SafeArrayGetUBound(array, 1) }
        .map_err(|error| format!("Could not read the selection bounds: {error}"))?;
    if upper < lower {
        return Ok(Vec::new());
    }

    let len = (upper - lower + 1) as usize;
    let mut data: *mut c_void = ptr::null_mut();
    unsafe { SafeArrayAccessData(array, &mut data) }
        .map_err(|error| format!("Could not read the selection bounds: {error}"))?;
    let _access = SafeArrayAccessGuard(array);
    if data.is_null() {
        return Ok(Vec::new());
    }

    let values = unsafe { slice::from_raw_parts(data.cast::<f64>(), len) };
    Ok(values
        .chunks_exact(4)
        .filter_map(|chunk| {
            let rect = SelectionRect {
                left: chunk[0],
                top: chunk[1],
                width: chunk[2],
                height: chunk[3],
            };
            (rect.left.is_finite()
                && rect.top.is_finite()
                && rect.width.is_finite()
                && rect.height.is_finite()
                && rect.width > 0.0
                && rect.height > 0.0)
                .then_some(rect)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_helpers_use_physical_coordinates() {
        let rect = SelectionRect {
            left: 10.0,
            top: 20.0,
            width: 40.0,
            height: 12.0,
        };
        assert_eq!(rect.center_x(), 30.0);
        assert_eq!(rect.bottom(), 32.0);
    }

    #[test]
    fn union_rects_spans_multiline_selection() {
        let union = union_rects(&[
            SelectionRect {
                left: 50.0,
                top: 100.0,
                width: 100.0,
                height: 20.0,
            },
            SelectionRect {
                left: 20.0,
                top: 125.0,
                width: 80.0,
                height: 20.0,
            },
        ])
        .unwrap();
        assert_eq!(union.left, 20.0);
        assert_eq!(union.top, 100.0);
        assert_eq!(union.width, 130.0);
        assert_eq!(union.height, 45.0);
    }

    #[test]
    fn key_input_marks_extended_and_release_flags() {
        let pressed = key_input(VK_INSERT, false, true);
        let released = key_input(VK_INSERT, true, true);
        assert_eq!(
            unsafe { pressed.Anonymous.ki.dwFlags },
            KEYEVENTF_EXTENDEDKEY
        );
        assert_eq!(
            unsafe { released.Anonymous.ki.dwFlags },
            KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
        );
    }

    #[test]
    fn fallback_copy_chords_are_balanced() {
        let c_inputs = ctrl_c_inputs();
        let c_keys = c_inputs.map(|input| unsafe { input.Anonymous.ki.wVk });
        assert_eq!(c_keys, [VK_LCONTROL, VK_C, VK_C, VK_LCONTROL]);
        assert_eq!(unsafe { c_inputs[2].Anonymous.ki.dwFlags }, KEYEVENTF_KEYUP);
        assert_eq!(unsafe { c_inputs[3].Anonymous.ki.dwFlags }, KEYEVENTF_KEYUP);

        let v_inputs = ctrl_v_inputs();
        let v_keys = v_inputs.map(|input| unsafe { input.Anonymous.ki.wVk });
        assert_eq!(v_keys, [VK_LCONTROL, VK_V, VK_V, VK_LCONTROL]);

        let ins_inputs = ctrl_insert_inputs();
        let ins_keys = ins_inputs.map(|input| unsafe { input.Anonymous.ki.wVk });
        assert_eq!(ins_keys, [VK_LCONTROL, VK_INSERT, VK_INSERT, VK_LCONTROL]);
        assert_eq!(
            unsafe { ins_inputs[2].Anonymous.ki.dwFlags },
            KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
        );
    }

    #[test]
    fn clipboard_fallback_requires_an_owner_window() {
        let cancelled = AtomicBool::new(false);
        let error = capture_with_copy_shortcut(
            HWND(ptr::null_mut()),
            None,
            0,
            None,
            SelectionEditability::Unknown,
            0,
            &cancelled,
        )
        .unwrap_err();
        assert!(error.contains("Gloss window"));
    }

    #[test]
    fn embedded_object_placeholder_requests_copy_semantics() {
        assert!(needs_copy_fallback("any color you want \u{fffc}"));
    }
}
