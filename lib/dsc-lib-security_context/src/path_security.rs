// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::path::Path;

/// Checks ownership and permissions for administrator-controlled settings paths.
/// Ancestors may allow creating children, but not replacing existing children.
#[must_use]
#[cfg(unix)]
pub fn has_admin_permissions(path: &Path, ancestor: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(metadata) = std::fs::metadata(path) else { return false };
    metadata.uid() == 0
        && (metadata.mode() & 0o022 == 0 || (ancestor && metadata.mode() & 0o1000 != 0))
}

#[cfg(windows)]
mod windows_security {
    use std::{path::Path, ptr};
    use windows::{
        core::{PCWSTR, PWSTR},
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::{
                ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce,
                IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
                WinBuiltinAdministratorsSid, WinLocalSystemSid,
                Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT},
            },
        },
    };

    pub(super) struct Descriptor(pub PSECURITY_DESCRIPTOR);
    impl Drop for Descriptor {
        fn drop(&mut self) {
            unsafe { let _ = LocalFree(Some(HLOCAL(self.0.0))); }
        }
    }

    fn trusted_sid(sid: PSID) -> bool {
        if sid.0.is_null() { return false; }
        if unsafe { IsWellKnownSid(sid, WinLocalSystemSid).as_bool()
            || IsWellKnownSid(sid, WinBuiltinAdministratorsSid).as_bool() } {
            return true;
        }
        let mut text = PWSTR::null();
        if unsafe { ConvertSidToStringSidW(sid, &mut text) }.is_err() { return false; }
        // TrustedInstaller owns some Windows system-directory ancestors.
        let trusted = unsafe { text.to_string() }.is_ok_and(|sid|
            sid == "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464");
        unsafe { let _ = LocalFree(Some(HLOCAL(text.0.cast()))); }
        trusted
    }

    pub(super) fn has_admin_permissions(path: &Path, ancestor: bool) -> bool {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
        let mut owner = PSID(ptr::null_mut());
        let mut dacl: *mut ACL = ptr::null_mut();
        let result = unsafe { GetNamedSecurityInfoW(
            PCWSTR(wide.as_ptr()), SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner), None, Some(&mut dacl), None, &mut descriptor.0,
        ) };
        if result.is_err() || dacl.is_null() || !trusted_sid(owner) { return false; }
        const DELETE_CHILD: u32 = 0x0040;
        const WRITE_CONTENT: u32 = 0x0096;
        const CHANGE_SECURITY_OR_DELETE: u32 = 0x000d_0000;
        const GENERIC_WRITE_OR_ALL: u32 = 0x5000_0000;
        let write_mask = CHANGE_SECURITY_OR_DELETE | DELETE_CHILD | GENERIC_WRITE_OR_ALL
            | if ancestor { 0 } else { WRITE_CONTENT };
        for index in 0..unsafe { (*dacl).AceCount } {
            let mut ace_ptr = ptr::null_mut();
            if unsafe { GetAce(dacl, u32::from(index), &mut ace_ptr) }.is_err() { return false; }
            let header = unsafe { &*ace_ptr.cast::<windows::Win32::Security::ACE_HEADER>() };
            if header.AceFlags & 0x08 != 0 || matches!(header.AceType, 1 | 6 | 10) { continue; }
            if header.AceType != 0 || usize::from(header.AceSize) < std::mem::size_of::<ACCESS_ALLOWED_ACE>() {
                return false;
            }
            let ace = unsafe { &*ace_ptr.cast::<ACCESS_ALLOWED_ACE>() };
            if ace.Mask & write_mask == 0 { continue; }
            if !trusted_sid(PSID((&raw const ace.SidStart).cast_mut().cast())) {
                return false;
            }
        }
        true
    }

    use std::os::windows::ffi::OsStrExt;

    pub(super) fn admin_descriptor(directory: bool) -> std::io::Result<Descriptor> {
        use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        let sddl = if directory {
            "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)"
        } else { "O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;BU)" };
        let sddl: Vec<_> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()), 1, &mut descriptor.0, None,
        ) }.map_err(std::io::Error::other)?;
        Ok(descriptor)
    }
}

/// Checks ownership and permissions for administrator-controlled settings paths.
#[must_use]
#[cfg(windows)]
pub fn has_admin_permissions(path: &Path, ancestor: bool) -> bool {
    windows_security::has_admin_permissions(path, ancestor)
}

/// Protects a newly created machine settings file or directory.
///
/// # Errors
/// Returns an error if its permissions cannot be updated.
pub fn protect_admin_path(path: &Path, directory: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(if directory { 0o755 } else { 0o644 }))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::{core::PCWSTR, Win32::Security::{
            DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, SetFileSecurityW,
        }};
        let descriptor = windows_security::admin_descriptor(directory)?;
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe { SetFileSecurityW(PCWSTR(wide.as_ptr()),
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, descriptor.0) }
            .ok()
            .map_err(std::io::Error::other)
    }
}

/// Creates a machine settings directory with administrator-only write access.
///
/// # Errors
/// Returns filesystem errors, including an error when the directory already exists.
pub fn create_admin_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::create_dir(path)?;
        protect_admin_path(path, true)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::{core::PCWSTR, Win32::{Security::SECURITY_ATTRIBUTES, Storage::FileSystem::CreateDirectoryW}};
        let descriptor = windows_security::admin_descriptor(true)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0.0,
            bInheritHandle: false.into(),
        };
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), Some(&attributes)) }
            .map_err(|error| std::io::Error::from_raw_os_error(error.code().0 & 0xffff))
    }
}
