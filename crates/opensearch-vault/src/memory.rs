use std::ops::{Deref, DerefMut};
use zeroize::{Zeroize, Zeroizing};

/// A 32-byte cryptographic key stored in OS-locked, zeroize-on-drop memory.
///
/// On Windows, `VirtualLock` prevents the backing page from being swapped to `pagefile.sys`.
#[derive(Zeroize)]
pub struct LockedKey {
    inner: Box<[u8; 32]>,
    #[zeroize(skip)]
    locked: bool,
}

impl LockedKey {
    /// Allocates a new `LockedKey` initialized with `bytes` and attempts to lock its memory.
    pub fn new(bytes: [u8; 32]) -> Self {
        let mut inner = Box::new(bytes);
        let locked = lock_memory(inner.as_mut_ptr(), 32);
        Self { inner, locked }
    }

    /// Allocates a zeroed `LockedKey`.
    pub fn zeroed() -> Self {
        Self::new([0u8; 32])
    }

    /// Returns whether the OS memory lock succeeded.
    pub fn is_os_locked(&self) -> bool {
        self.locked
    }

    /// Returns an immutable slice view of the key bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.inner
    }
}

impl Drop for LockedKey {
    fn drop(&mut self) {
        self.inner.zeroize();
        if self.locked {
            unlock_memory(self.inner.as_mut_ptr(), 32);
            self.locked = false;
        }
    }
}

impl Deref for LockedKey {
    type Target = [u8; 32];
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for LockedKey {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

/// Allocates a zeroizing byte buffer for transient plaintext pages.
pub fn zeroizing_vec(len: usize) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(vec![0u8; len])
}

/// Disables Windows Error Reporting crash dumps and critical-error dialogs for this process
/// so key material is never written to minidumps.
pub fn harden_process_memory() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        };
        use windows_sys::Win32::System::ErrorReporting::{
            WerSetFlags, WER_FAULT_REPORTING_NO_UI,
        };
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        let _ = WerSetFlags(WER_FAULT_REPORTING_NO_UI);
    }
}

fn lock_memory(ptr: *mut u8, len: usize) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Memory::VirtualLock;
        VirtualLock(ptr.cast(), len) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = (ptr, len);
        false
    }
}

fn unlock_memory(ptr: *mut u8, len: usize) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Memory::VirtualUnlock;
        let _ = VirtualUnlock(ptr.cast(), len);
    }
    #[cfg(not(windows))]
    {
        let _ = (ptr, len);
    }
}
