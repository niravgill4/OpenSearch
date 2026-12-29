//! Asks Windows to check that the person at the computer is its user.

use windows::core::{factory, HSTRING};
use windows::Foundation::IAsyncOperation;
use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// The window the user is looking at, as a number that may go to another thread.
pub fn front_window() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Waits for the user to answer, so it must not run on the window's thread.
pub fn confirm(window: isize, reason: &str) -> windows::core::Result<bool> {
    let verifier = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    let answer: IAsyncOperation<UserConsentVerificationResult> = unsafe {
        verifier.RequestVerificationForWindowAsync(HWND(window as *mut _), &HSTRING::from(reason))?
    };
    Ok(answer.get()? == UserConsentVerificationResult::Verified)
}
