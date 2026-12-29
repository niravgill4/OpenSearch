//! What Windows' WebView2 can do that wry does not offer: block single requests, ask before a
//! website uses the camera and the like, and keep the browser's shortcuts working in a page.

use std::sync::Arc;

use opensearch_guard::rules::Permission;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, PermissionRequestedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler, WindowCloseRequestedEventHandler,
};
use windows::core::{Interface, Result, HSTRING, PWSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use wry::{WebView, WebViewExtWindows};

use crate::filters::Filters;
use crate::webviews::{Answer, Owner, WebEvent};

/// Sends the browser's shortcuts to it, because a page that has the keyboard receives every key.
pub fn forward_shortcuts(webview: &WebView, send: impl Fn(WebEvent) + 'static) -> Result<()> {
    let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
        unsafe {
            args.KeyEventKind(&mut kind)?;
            args.VirtualKey(&mut key)?;
        }
        let pressed = kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
            || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
        let held = |key: u16| unsafe { GetKeyState(key.into()) } < 0;
        let (control, alt, shift) = (held(VK_CONTROL.0), held(VK_MENU.0), held(VK_SHIFT.0));
        if let Some(command) = shortcut(key, control, alt, shift).filter(|_| pressed) {
            unsafe { args.SetHandled(true)? };
            send(WebEvent::Shortcut(command));
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { webview.controller().add_AcceleratorKeyPressed(&handler, &mut token) }
}

fn shortcut(key: u32, control: bool, alt: bool, shift: bool) -> Option<&'static str> {
    const TAB: u32 = 0x09;
    const LEFT: u32 = 0x25;
    const RIGHT: u32 = 0x27;
    const F5: u32 = 0x74;
    Some(match (char::from_u32(key)?, control, alt) {
        ('T', true, false) if !shift => "new_tab",
        ('W', true, false) if !shift => "close_tab",
        ('R', true, false) => "reload",
        ('L', true, false) => "edit_address",
        ('D', true, false) => "bookmark",
        ('S', true, false) if shift => "voice",
        _ if key == F5 && !alt => "reload",
        _ if key == TAB && control => if shift { "previous_tab" } else { "next_tab" },
        _ if key == LEFT && alt && !control => "back",
        _ if key == RIGHT && alt && !control => "forward",
        _ => return None,
    })
}

/// Checks every request a website makes against the filters.
pub fn block_requests(webview: &WebView, filters: Arc<Filters>) -> Result<()> {
    let core = unsafe { webview.controller().CoreWebView2()? };
    let environment = unsafe { core.cast::<ICoreWebView2_2>()?.Environment()? };
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |core, args| {
        let (Some(core), Some(args)) = (core, args) else { return Ok(()) };
        let (mut url, mut page) = (PWSTR::null(), PWSTR::null());
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
        unsafe {
            args.Request()?.Uri(&mut url)?;
            core.Source(&mut page)?;
            args.ResourceContext(&mut context)?;
        }
        let kind = match context {
            // Whether a page may open is decided before it is requested.
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST => "xmlhttprequest",
            _ => "other",
        };
        if filters.blocks_request(&take_pwstr(url), &take_pwstr(page), kind) {
            unsafe {
                let refusal = environment.CreateWebResourceResponse(
                    None,
                    403,
                    &HSTRING::from("Blocked"),
                    &HSTRING::new(),
                )?;
                args.SetResponse(&refusal)?;
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        core.AddWebResourceRequestedFilter(&HSTRING::from("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        core.add_WebResourceRequested(&handler, &mut token)
    }
}

/// Passes on what websites ask of the browser's passkeys. wry has a handler for messages too, but
/// it stops the program when a page's address is one it cannot read.
pub(crate) fn hear_passkeys(webview: &WebView, owner: Arc<Owner>, send: impl Fn(WebEvent) + 'static) -> Result<()> {
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut url, mut message) = (PWSTR::null(), PWSTR::null());
        // Anything but text is not ours.
        if unsafe { args.TryGetWebMessageAsString(&mut message) }.is_ok() {
            unsafe { args.Source(&mut url)? };
            send(WebEvent::Passkey { tab: owner.tab(), url: take_pwstr(url), message: take_pwstr(message) });
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { webview.controller().CoreWebView2()?.add_WebMessageReceived(&handler, &mut token) }
}

/// Turns a website's request for the camera and the like into a question for the user. Kinds
/// the browser has no words for are refused.
pub(crate) fn ask_for_permissions(
    webview: &WebView,
    owner: Arc<Owner>,
    send: impl Fn(WebEvent) + 'static,
) -> Result<()> {
    let handler = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
        let mut url = PWSTR::null();
        unsafe {
            args.PermissionKind(&mut kind)?;
            args.Uri(&mut url)?;
        }
        let permission = match kind {
            COREWEBVIEW2_PERMISSION_KIND_CAMERA => Permission::Camera,
            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Permission::Microphone,
            COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => Permission::Location,
            COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => Permission::Notifications,
            COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => Permission::Clipboard,
            COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY => return Ok(()),
            _ => return unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) },
        };
        let deferral = unsafe { args.GetDeferral()? };
        let answer: Answer = Box::new(move |allowed| {
            let state = if allowed {
                COREWEBVIEW2_PERMISSION_STATE_ALLOW
            } else {
                COREWEBVIEW2_PERMISSION_STATE_DENY
            };
            unsafe {
                // This browser remembers the answer itself, in the vault.
                if let Ok(args) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                    let _ = args.SetSavesInProfile(false);
                }
                let _ = args.SetState(state);
                let _ = deferral.Complete();
            }
        });
        send(WebEvent::Permission { tab: owner.tab(), url: take_pwstr(url), permission, answer });
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { webview.controller().CoreWebView2()?.add_PermissionRequested(&handler, &mut token) }
}

/// Tells the browser that a page has closed itself, as sign-in windows do when they are done.
pub(crate) fn hear_closing(webview: &WebView, owner: Arc<Owner>, send: impl Fn(WebEvent) + 'static) -> Result<()> {
    let handler = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
        send(WebEvent::Closed { tab: owner.tab() });
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { webview.controller().CoreWebView2()?.add_WindowCloseRequested(&handler, &mut token) }
}
