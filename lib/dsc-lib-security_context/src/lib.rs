// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod path_security;
pub use path_security::{create_admin_directory, has_admin_file_permissions, has_admin_permissions, protect_admin_path};
pub use path_security::{has_user_directory_permissions, has_user_tree_permissions};
#[cfg(windows)]
pub use path_security::{create_private_user_directory, create_private_user_file, has_private_user_file_permissions, has_private_user_permissions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityContext {
    Admin,
    User,
}

#[cfg(target_os = "windows")]
#[must_use]
pub fn get_security_context() -> SecurityContext {
    use is_elevated::is_elevated;
    if is_elevated() {
        return SecurityContext::Admin;
    }
    SecurityContext::User
}

#[cfg(not(target_os = "windows"))]
#[must_use]
pub fn get_security_context() -> SecurityContext {
    use nix::unistd::Uid;

    if Uid::effective().is_root() {
        return SecurityContext::Admin;
    }
    SecurityContext::User
}
