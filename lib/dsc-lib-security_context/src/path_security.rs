// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::path::Path;

/// Check a Unix directory used by the current user. Ancestors may also be
/// root-owned or sticky, but must not permit replacing another user's children.
#[must_use]
#[cfg(unix)]
pub fn has_user_directory_permissions(path: &Path, ancestor: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(path) = std::path::absolute(path) else { return false };
    if !std::fs::metadata(&path).is_ok_and(|metadata| metadata.is_dir()) { return false; }
    let uid = nix::unistd::Uid::effective().as_raw();
    let mut pending = vec![(path, ancestor)];
    let mut checked = std::collections::HashSet::new();
    let mut links = 0;
    while let Some((path, ancestor)) = pending.pop() {
        if !checked.insert((path.clone(), ancestor)) { continue; }
        let Ok(metadata) = std::fs::symlink_metadata(&path) else { return false };
        if metadata.uid() != uid && !(ancestor && metadata.uid() == 0) {
            return false;
        }
        if metadata.is_symlink() {
            links += 1;
            if !ancestor || links > 40 { return false; }
            let Ok(target) = std::fs::read_link(&path) else { return false };
            let Some(parent) = path.parent() else { return false };
            pending.push((parent.join(target), true));
        } else if !metadata.is_dir()
            || (metadata.mode() & 0o022 != 0 && !(ancestor && metadata.mode() & 0o1000 != 0)) {
            return false;
        }
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            pending.push((parent.to_path_buf(), true));
        }
    }
    true
}

/// Check that a cached payload contains only trusted regular files and
/// directories without write access for other users. Links are never trusted.
#[must_use]
pub fn has_user_tree_permissions(path: &Path) -> bool {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        let Ok(metadata) = std::fs::symlink_metadata(&path) else { return false };
        if !metadata.is_dir() && !metadata.is_file() {
            return false;
        }
        #[cfg(unix)]
        if metadata.uid() != nix::unistd::Uid::effective().as_raw() || metadata.mode() & 0o022 != 0 {
            return false;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 || !windows_security::has_user_permissions(&path, false, false) {
                return false;
            }
        }
        if metadata.is_dir() {
            let Ok(entries) = std::fs::read_dir(path) else { return false };
            for entry in entries {
                let Ok(entry) = entry else { return false };
                pending.push(entry.path());
            }
        }
    }
    true
}

/// Checks ownership and permissions for administrator-controlled settings paths.
/// Ancestors may allow creating children, but not replacing existing children.
#[must_use]
#[cfg(unix)]
pub fn has_admin_permissions(path: &Path, ancestor: bool) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else { return false };
    unix_permissions(&metadata, ancestor)
}

#[cfg(unix)]
fn unix_permissions(metadata: &std::fs::Metadata, ancestor: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.uid() == 0
        && (metadata.mode() & 0o022 == 0 || (ancestor && metadata.mode() & 0o1000 != 0))
}

/// Checks administrator ownership and write permissions on an already-open file.
#[must_use]
#[cfg(unix)]
pub fn has_admin_file_permissions(file: &std::fs::File) -> bool {
    file.metadata().is_ok_and(|metadata| unix_permissions(&metadata, false))
}

#[cfg(windows)]
mod windows_security {
    use std::{path::Path, ptr};
    use windows::{
        core::{PCWSTR, PWSTR},
        Win32::{
            Foundation::{HANDLE, HLOCAL, LocalFree},
            Security::{
                ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce,
                IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
                WinBuiltinAdministratorsSid, WinLocalSystemSid,
                Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, GetSecurityInfo, SE_FILE_OBJECT},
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

    fn path_has_permissions(path: &Path, ancestor: bool, private: bool, trusted: impl Fn(PSID) -> bool) -> bool {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
        let mut owner = PSID(ptr::null_mut());
        let mut dacl: *mut ACL = ptr::null_mut();
        let result = unsafe { GetNamedSecurityInfoW(
            PCWSTR(wide.as_ptr()), SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner), None, Some(&mut dacl), None, &mut descriptor.0,
        ) };
        result.is_ok() && descriptor_has_permissions(owner, dacl, ancestor, private, trusted)
    }

    pub(super) fn has_admin_permissions(path: &Path, ancestor: bool) -> bool {
        path_has_permissions(path, ancestor, false, trusted_sid)
    }

    fn current_user_sid() -> Option<Vec<usize>> {
        use windows::Win32::{
            Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER},
            Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        };
        struct Token(HANDLE);
        impl Drop for Token {
            fn drop(&mut self) {
                unsafe { let _ = CloseHandle(self.0); }
            }
        }
        let mut token = Token(HANDLE::default());
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token.0) }.ok()?;
        let mut required = 0;
        let sizing = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut required) };
        if !matches!(sizing, Err(error) if error.code() == ERROR_INSUFFICIENT_BUFFER.into())
            || (required as usize) < std::mem::size_of::<TOKEN_USER>() {
            return None;
        }
        // The aligned buffer owns TOKEN_USER and the SID to which it points.
        let mut buffer = vec![0_usize; (required as usize).div_ceil(std::mem::size_of::<usize>())];
        unsafe {
            GetTokenInformation(token.0, TokenUser, Some(buffer.as_mut_ptr().cast()), required, &mut required)
        }.ok()?;
        Some(buffer)
    }

    pub(super) fn has_user_permissions(path: &Path, ancestor: bool, private: bool) -> bool {
        use windows::Win32::Security::TOKEN_USER;
        let Some(buffer) = current_user_sid() else { return false };
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        path_has_permissions(path, ancestor, private, |sid| trusted_user_sid(sid, user.User.Sid))
    }

    fn trusted_user_sid(sid: PSID, current: PSID) -> bool {
        use windows::Win32::Security::EqualSid;
        trusted_sid(sid) || (!sid.0.is_null() && unsafe { EqualSid(sid, current).is_ok() })
    }

    pub(super) fn has_admin_file_permissions(file: &std::fs::File) -> bool {
        file_has_permissions(file, false, trusted_sid)
    }

    pub(super) fn has_private_user_file_permissions(file: &std::fs::File) -> bool {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        use windows::Win32::Security::TOKEN_USER;
        if !file.metadata().is_ok_and(|metadata| metadata.is_file()
            && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0) {
            return false;
        }
        let Some(buffer) = current_user_sid() else { return false };
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        file_has_permissions(file, true, |sid| trusted_user_sid(sid, user.User.Sid))
    }

    fn file_has_permissions(file: &std::fs::File, private: bool, trusted: impl Fn(PSID) -> bool) -> bool {
        use std::os::windows::io::AsRawHandle;
        let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
        let mut owner = PSID(ptr::null_mut());
        let mut dacl: *mut ACL = ptr::null_mut();
        let result = unsafe { GetSecurityInfo(
            HANDLE(file.as_raw_handle()), SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner), None, Some(&mut dacl), None, Some(&mut descriptor.0),
        ) };
        result.is_ok() && descriptor_has_permissions(owner, dacl, false, private, trusted)
    }

    fn descriptor_has_permissions(owner: PSID, dacl: *mut ACL, ancestor: bool, private: bool, trusted: impl Fn(PSID) -> bool) -> bool {
        if dacl.is_null() || !trusted(owner) { return false; }
        const DELETE_CHILD: u32 = 0x0040;
        const WRITE_CONTENT: u32 = 0x0116;
        const CHANGE_SECURITY_OR_DELETE: u32 = 0x000d_0000;
        const GENERIC_WRITE_OR_ALL: u32 = 0x5000_0000;
        let access_mask = if private { u32::MAX } else {
            CHANGE_SECURITY_OR_DELETE | DELETE_CHILD | GENERIC_WRITE_OR_ALL
                | if ancestor { 0 } else { WRITE_CONTENT }
        };
        for index in 0..unsafe { (*dacl).AceCount } {
            let mut ace_ptr = ptr::null_mut();
            if unsafe { GetAce(dacl, u32::from(index), &mut ace_ptr) }.is_err() { return false; }
            let header = unsafe { &*ace_ptr.cast::<windows::Win32::Security::ACE_HEADER>() };
            if (!private && header.AceFlags & 0x08 != 0) || matches!(header.AceType, 1 | 6 | 10 | 12) { continue; }
            let minimum_size = match header.AceType {
                0 | 9 => std::mem::size_of::<ACCESS_ALLOWED_ACE>(),
                // Object ACEs include flags before their optional GUIDs and SID.
                5 | 11 => 16,
                _ => return false,
            };
            if usize::from(header.AceSize) < minimum_size {
                return false;
            }
            let ace = unsafe { &*ace_ptr.cast::<ACCESS_ALLOWED_ACE>() };
            if ace.Mask & access_mask == 0 { continue; }
            if header.AceType != 0 || !trusted(PSID((&raw const ace.SidStart).cast_mut().cast())) {
                return false;
            }
        }
        true
    }

    use std::os::windows::ffi::OsStrExt;

    pub(super) fn create_private_user_file(path: &Path) -> std::io::Result<std::fs::File> {
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::{
            Foundation::{GENERIC_READ, GENERIC_WRITE},
            Security::{SECURITY_ATTRIBUTES, TOKEN_USER, Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW},
            Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE},
        };
        let buffer = current_user_sid().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::PermissionDenied))?;
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        let mut sid = PWSTR::null();
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) }.map_err(std::io::Error::other)?;
        let current = unsafe { sid.to_string() };
        unsafe { let _ = LocalFree(Some(HLOCAL(sid.0.cast()))); }
        let sddl: Vec<_> = format!("D:P(A;;FA;;;{})(A;;FA;;;SY)(A;;FA;;;BA)", current.map_err(std::io::Error::other)?)
            .encode_utf16().chain(Some(0)).collect();
        let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()), 1, &mut descriptor.0, None,
        ) }.map_err(std::io::Error::other)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0.0,
            bInheritHandle: false.into(),
        };
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let handle = unsafe {
            CreateFileW(PCWSTR(wide.as_ptr()), (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, Some(&attributes),
                CREATE_NEW, FILE_ATTRIBUTE_NORMAL, None)
        }.map_err(|error| std::io::Error::from_raw_os_error(error.code().0 & 0xffff))?;
        // CreateFileW returned an owned handle; File now closes it.
        Ok(unsafe { std::fs::File::from_raw_handle(handle.0) })
    }

    fn descriptor_from_sddl(sddl: &str) -> std::io::Result<Descriptor> {
        use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        let sddl: Vec<_> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()), 1, &mut descriptor.0, None,
        ) }.map_err(std::io::Error::other)?;
        Ok(descriptor)
    }

    pub(super) fn admin_descriptor(directory: bool) -> std::io::Result<Descriptor> {
        let sddl = if directory {
            "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)"
        } else { "O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;BU)" };
        descriptor_from_sddl(sddl)
    }

    fn current_user_sid_string() -> std::io::Result<String> {
        use windows::Win32::Security::TOKEN_USER;
        let buffer = current_user_sid().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::PermissionDenied))?;
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        let mut text = PWSTR::null();
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }.map_err(std::io::Error::other)?;
        let sid = unsafe { text.to_string() };
        unsafe { let _ = LocalFree(Some(HLOCAL(text.0.cast()))); }
        sid.map_err(std::io::Error::other)
    }

    pub(super) fn private_descriptor() -> std::io::Result<Descriptor> {
        let sid = current_user_sid_string()?;
        descriptor_from_sddl(&format!("D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"))
    }

    pub(super) fn create_directory(path: &Path, descriptor: &Descriptor) -> std::io::Result<()> {
        use windows::Win32::{Security::SECURITY_ATTRIBUTES, Storage::FileSystem::CreateDirectoryW};
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0.0,
            bInheritHandle: false.into(),
        };
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), Some(&attributes)) }
            .map_err(|error| std::io::Error::from_raw_os_error(error.code().0 & 0xffff))
    }

    #[test]
    fn private_directory_blocks_read_access_inherited_from_parent() {
        let sid = current_user_sid_string().unwrap();
        let public_sddl = format!("D:P(A;OICI;FA;;;{sid})(A;OICI;FR;;;AU)");
        let parent = std::env::temp_dir().join(format!("dsc-private-dacl-{}", std::process::id()));
        create_directory(&parent, &descriptor_from_sddl(&public_sddl).unwrap()).unwrap();
        let inherited = parent.join("inherited");
        std::fs::create_dir(&inherited).unwrap();
        assert!(has_user_permissions(&inherited, false, false));
        assert!(!has_user_permissions(&inherited, false, true));

        let private = parent.join("private");
        super::create_private_user_directory(&private).unwrap();
        let file = private.join("snapshot");
        std::fs::write(&file, b"private").unwrap();
        assert!(has_user_permissions(&private, false, true));
        assert!(has_user_permissions(&file, false, true));
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(private).unwrap();
        std::fs::remove_dir(inherited).unwrap();
        std::fs::remove_dir(parent).unwrap();
    }

    #[test]
    fn user_cache_permissions_reject_foreign_owners_and_writers() {
        use windows::Win32::Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            EqualSid, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, TOKEN_USER,
        };
        let buffer = current_user_sid().unwrap();
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        let mut text = PWSTR::null();
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }.unwrap();
        let current = unsafe { text.to_string() }.unwrap();
        unsafe { let _ = LocalFree(Some(HLOCAL(text.0.cast()))); }
        for (owner, access, ancestor, expected) in [
            (current.as_str(), "FR", false, true),
            ("BA", "FR", false, true),
            ("AU", "FR", false, false),
            (current.as_str(), "FW", false, false),
            (current.as_str(), "WD", false, false),
            (current.as_str(), "WO", false, false),
            (current.as_str(), "SD", false, false),
            (current.as_str(), "0x4", true, true),
            (current.as_str(), "0x40", true, false),
            (current.as_str(), "NULL", false, false),
        ] {
            let dacl = if access == "NULL" { "NO_ACCESS_CONTROL".to_string() } else {
                format!("P(A;;FA;;;{current})(A;;FA;;;SY)(A;;FA;;;BA)(A;;{access};;;BU)")
            };
            let sddl: Vec<_> = format!("O:{owner}G:BAD:{dacl}").encode_utf16().chain(Some(0)).collect();
            let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
            let mut owner = PSID(ptr::null_mut());
            let mut dacl = ptr::null_mut();
            let mut present = false.into();
            let mut defaulted = false.into();
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), 1, &mut descriptor.0, None).unwrap();
                GetSecurityDescriptorOwner(descriptor.0, &mut owner, &mut defaulted).unwrap();
                GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted).unwrap();
            }
            assert_eq!(descriptor_has_permissions(owner, dacl, ancestor, false, |sid|
                trusted_sid(sid) || (!sid.0.is_null() && unsafe { EqualSid(sid, user.User.Sid).is_ok() })),
                expected, "{access}, ancestor: {ancestor}");
        }
    }

    #[test]
    fn accepts_supported_read_only_aces_but_rejects_writes_and_unknown_aces() {
        use windows::Win32::Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityDescriptorDacl, GetSecurityDescriptorOwner,
        };
        for (syntax, ace_type) in [("A", 0), ("OA", 5), ("A", 9), ("OA", 11), ("A", 255)] {
        for access in ["FR", "0x100"] {
            let sddl: Vec<_> = format!("O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)({syntax};;{access};;;BU)")
                .encode_utf16().chain(Some(0)).collect();
            let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR(ptr::null_mut()));
            let mut owner = PSID(ptr::null_mut());
            let mut dacl = ptr::null_mut();
            let mut present = false.into();
            let mut defaulted = false.into();
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(sddl.as_ptr()), 1, &mut descriptor.0, None,
                ).unwrap();
                GetSecurityDescriptorOwner(descriptor.0, &mut owner, &mut defaulted).unwrap();
                GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted).unwrap();
                let mut user_ace = ptr::null_mut();
                GetAce(dacl, 2, &mut user_ace).unwrap();
                (*user_ace.cast::<windows::Win32::Security::ACE_HEADER>()).AceType = ace_type;
            }
            assert_eq!(descriptor_has_permissions(owner, dacl, false, false, trusted_sid),
                access == "FR" && ace_type != 255, "{ace_type}: {access}");
        }
        }
    }
}

/// Checks current-user or privileged ownership and excludes other Windows writers.
#[must_use]
#[cfg(windows)]
pub fn has_user_directory_permissions(path: &Path, ancestor: bool) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
        && windows_security::has_user_permissions(path, ancestor, false)
}

/// Rejects access granted to principals other than the current user and trusted system identities.
#[must_use]
#[cfg(windows)]
pub fn has_private_user_permissions(path: &Path) -> bool {
    windows_security::has_user_permissions(path, false, true)
}

/// Creates a directory with a protected, inheritable DACL for the current user and system administrators.
///
/// # Errors
/// Returns filesystem errors, including an error when the directory already exists.
#[cfg(windows)]
pub fn create_private_user_directory(path: &Path) -> std::io::Result<()> {
    let descriptor = windows_security::private_descriptor()?;
    windows_security::create_directory(path, &descriptor)
}

/// Checks ownership and permissions for administrator-controlled settings paths.
#[must_use]
#[cfg(windows)]
pub fn has_admin_permissions(path: &Path, ancestor: bool) -> bool {
    windows_security::has_admin_permissions(path, ancestor)
}

/// Checks administrator ownership and write permissions on an already-open file.
#[must_use]
#[cfg(windows)]
pub fn has_admin_file_permissions(file: &std::fs::File) -> bool {
    windows_security::has_admin_file_permissions(file)
}

/// Checks that an open regular file is not a reparse point and grants access only to trusted principals.
#[must_use]
#[cfg(windows)]
pub fn has_private_user_file_permissions(file: &std::fs::File) -> bool {
    windows_security::has_private_user_file_permissions(file)
}

/// Creates a new file without inheriting directory permissions.
///
/// # Errors
/// Returns an error if the file already exists or cannot be created with private permissions.
#[cfg(windows)]
pub fn create_private_user_file(path: &Path) -> std::io::Result<std::fs::File> {
    windows_security::create_private_user_file(path)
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
        create_unix_admin_directory(path)?;
        protect_admin_path(path, true)
    }

    #[cfg(windows)]
    {
        let descriptor = windows_security::admin_descriptor(true)?;
        windows_security::create_directory(path, &descriptor)
    }
}

#[cfg(unix)]
fn create_unix_admin_directory(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o755).create(path)
}

#[test]
#[cfg(unix)]
fn machine_directory_creation_never_grants_untrusted_write_access() {
    use std::os::unix::fs::PermissionsExt;
    const CHILD: &str = "DSC_TEST_ATOMIC_MACHINE_DIRECTORY_UMASK";
    let Some(mask) = std::env::var_os(CHILD) else {
        for mask in ["000", "077"] {
            let status = std::process::Command::new("sh")
                .args(["-c", "umask \"$1\"; shift; exec \"$@\"", "sh", mask])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", "path_security::machine_directory_creation_never_grants_untrusted_write_access", "--nocapture"])
                .env(CHILD, mask).status().unwrap();
            assert!(status.success());
        }
        return;
    };
    let path = std::env::temp_dir().join(format!("dsc-machine-directory-{}-{}", std::process::id(), mask.to_string_lossy()));
    create_unix_admin_directory(&path).unwrap();
    let initial = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    protect_admin_path(&path, true).unwrap();
    let final_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    std::fs::remove_dir(&path).unwrap();
    assert_eq!(initial, if mask == "000" { 0o755 } else { 0o700 });
    assert_eq!(final_mode, 0o755);
}
