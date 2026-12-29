//! Starts WebView2's processes on a thread of their own, because that takes seconds the first time
//! and the window would stand still for as long. A first WebView with the same folder and arguments
//! then joins the processes that are there. Doing it on the window's thread without waiting holds up
//! the keyboard.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler,
};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName, LOCALE_ALLOW_NEUTRAL_NAMES, MAX_LOCALE_NAME};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, KillTimer, PeekMessageW, SetTimer, TranslateMessage, HWND_MESSAGE,
    MSG, PM_REMOVE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

/// Keeps the processes running until it is dropped, by when a WebView of the window should.
pub struct Engine {
    /// Closed when there is nothing more to wait for.
    starting: Receiver<()>,
    _until: Sender<()>,
}

impl Engine {
    pub fn start(folder: PathBuf, arguments: String) -> Self {
        let (busy, starting) = mpsc::channel();
        let (until, ended) = mpsc::channel();
        std::thread::spawn(move || {
            // The window's own WebView reports what is wrong, if something is.
            let _ = run(&folder, arguments, busy, &ended);
        });
        Self { starting, _until: until }
    }

    /// Whether there is nothing more to wait for: the processes run, or could not be started.
    pub fn is_ready(&self) -> bool {
        matches!(self.starting.try_recv(), Err(TryRecvError::Disconnected))
    }
}

/// While it exists, waiting for a WebView looks again every 50 ms whether it is there. The wait looks
/// only after a message, and the last one can have come before it.
pub struct Awake(usize);

impl Awake {
    pub fn new() -> Self {
        Self(unsafe { SetTimer(None, 0, 50, None) })
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let _ = unsafe { KillTimer(None, self.0) };
    }
}

fn run(folder: &std::path::Path, arguments: String, busy: Sender<()>, ended: &Receiver<()>) -> webview2_com::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;
        let _awake = Awake::new();
        let view = environment(folder, arguments).and_then(|environment| {
            let (send, made) = mpsc::channel();
            let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
                let _ = send.send(result.and_then(|()| controller.ok_or_else(|| E_POINTER.into())));
                Ok(())
            }));
            environment.CreateCoreWebView2Controller(window, &handler)?;
            Ok(webview2_com::wait_with_pump(made)??)
        });
        drop(busy);
        while view.is_ok() && matches!(ended.recv_timeout(Duration::from_millis(20)), Err(RecvTimeoutError::Timeout)) {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        let closed = view.and_then(|view| Ok(view.Close()?));
        let _ = DestroyWindow(window);
        CoUninitialize();
        closed
    }
}

/// The same options as wry gives. WebView2 refuses a second set for the same folder.
unsafe fn environment(folder: &std::path::Path, arguments: String) -> webview2_com::Result<ICoreWebView2Environment> {
    let options = CoreWebView2EnvironmentOptions::default();
    options.set_additional_browser_arguments(arguments);
    options.set_are_browser_extensions_enabled(false);
    let mut language = [0; MAX_LOCALE_NAME as usize];
    LCIDToLocaleName(GetUserDefaultUILanguage().into(), Some(&mut language), LOCALE_ALLOW_NEUTRAL_NAMES);
    options.set_language(String::from_utf16_lossy(&language));
    options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_DEFAULT);

    let (send, made) = mpsc::channel();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
        let _ = send.send(result.and_then(|()| environment.ok_or_else(|| E_POINTER.into())));
        Ok(())
    }));
    CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &HSTRING::from(folder),
        &ICoreWebView2EnvironmentOptions::from(options),
        &handler,
    )?;
    Ok(webview2_com::wait_with_pump(made)??)
}
