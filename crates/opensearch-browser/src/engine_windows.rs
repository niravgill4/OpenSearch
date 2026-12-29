//! Starts WebView2's processes while the window is drawn already. Making a WebView waits for them,
//! which takes seconds the first time, and the window would stand still for as long. This asks for
//! them without waiting: the answers come through the window's own message loop. A first WebView
//! with the same folder and arguments then joins the processes that are there.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::{Rc, Weak};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler,
};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName, LOCALE_ALLOW_NEUTRAL_NAMES, MAX_LOCALE_NAME};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};

/// Keeps the processes running until it is dropped, by when a WebView of the window should.
pub struct Engine(Rc<Hidden>);

/// A WebView that is never shown.
struct Hidden {
    window: HWND,
    view: RefCell<Option<ICoreWebView2Controller>>,
    is_over: Cell<bool>,
}

impl Engine {
    /// Call on the window's thread, once its message loop is made.
    pub fn start(folder: &Path, arguments: String) -> Result<Self> {
        unsafe {
            // Harmless where the window did it already.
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
            let hidden = Rc::new(Hidden { window, view: RefCell::new(None), is_over: Cell::new(false) });
            ask(folder, arguments, Rc::downgrade(&hidden))?;
            Ok(Self(hidden))
        }
    }

    /// Whether there is nothing more to wait for: the processes run, or could not be started, which
    /// the window's own WebView then reports.
    pub fn is_ready(&self) -> bool {
        self.0.is_over.get()
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            if let Some(view) = self.view.take() {
                let _ = view.Close();
            }
            let _ = DestroyWindow(self.window);
        }
    }
}

/// Uses the same options as wry. WebView2 refuses a second set for the same folder.
unsafe fn ask(folder: &Path, arguments: String, hidden: Weak<Hidden>) -> Result<()> {
    let options = CoreWebView2EnvironmentOptions::default();
    options.set_additional_browser_arguments(arguments);
    options.set_are_browser_extensions_enabled(false);
    let mut language = [0; MAX_LOCALE_NAME as usize];
    LCIDToLocaleName(GetUserDefaultUILanguage().into(), Some(&mut language), LOCALE_ALLOW_NEUTRAL_NAMES);
    options.set_language(String::from_utf16_lossy(&language));
    options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_DEFAULT);

    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
        let Some(waiting) = hidden.upgrade() else { return Ok(()) };
        let asked = result.and_then(|()| {
            let environment = environment.ok_or(E_POINTER)?;
            let b = std::time::Instant::now();
            let r = environment.CreateCoreWebView2Controller(waiting.window, &when_made(hidden));
            crate::timing("X ask controller", b);
            r
        });
        waiting.is_over.set(asked.is_err());
        Ok(())
    }));
    let b = std::time::Instant::now();
    let r = CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &HSTRING::from(folder),
        &ICoreWebView2EnvironmentOptions::from(options),
        &handler,
    );
    crate::timing("X ask environment", b);
    r
}

fn when_made(hidden: Weak<Hidden>) -> ICoreWebView2CreateCoreWebView2ControllerCompletedHandler {
    CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |_, view| {
        match (hidden.upgrade(), view) {
            (Some(hidden), view) => {
                hidden.view.replace(view);
                hidden.is_over.set(true);
            }
            (None, Some(view)) => unsafe { view.Close()? },
            (None, None) => {}
        }
        Ok(())
    }))
}
