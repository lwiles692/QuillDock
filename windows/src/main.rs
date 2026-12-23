#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod accessibility_uia;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod editor_view;
#[cfg(windows)]
mod find_bar;
#[cfg(windows)]
mod hotkey;
#[cfg(windows)]
mod ime;
#[cfg(windows)]
mod updater;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    use windows::core::w;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW,
    };

    unsafe {
        let single = CreateMutexW(None, false, w!("Local\\QuillDock.Editor.1"));
        if single.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(w!("QuillDock.Editor.1"), None) {
                let mut pid = 0u32;
                GetWindowThreadProcessId(other, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(other, window::REOPEN_MSG, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let instance = GetModuleHandleW(None).unwrap_or_default();
        std::process::exit(window::run(instance.into()));
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("quill-windows is only intended to run on Windows.");
}
