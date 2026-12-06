//! Private runtime-file permissions for decrypted SSH keys.

#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::io::Result;
#[cfg(unix)]
use std::path::Path;

#[cfg(unix)]
pub fn ensure_private_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(unix)]
pub fn prepare_private_file(path: &Path) -> Result<File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false).mode(0o600);
    let file = options.open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    file.set_len(0)?;
    Ok(file)
}

#[cfg(windows)]
pub(crate) mod windows {
    use std::ffi::{OsStr, OsString, c_void};
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HLOCAL, LocalFree};
    #[cfg(test)]
    use windows_sys::Win32::Security::Authorization::GetNamedSecurityInfoW;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    #[cfg(test)]
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, GetSecurityDescriptorControl, SE_DACL_PROTECTED,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
        PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    #[cfg(test)]
    use windows_sys::Win32::Security::{CONTAINER_INHERIT_ACE, INHERITED_ACE, OBJECT_INHERIT_ACE};
    #[cfg(test)]
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    #[cfg(test)]
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: this wrapper owns a valid handle returned by OpenProcessToken.
            unsafe { CloseHandle(self.0) };
        }
    }

    struct LocalMemory(*mut c_void);

    impl Drop for LocalMemory {
        fn drop(&mut self) {
            // SAFETY: all values wrapped here are LocalAlloc-owned pointers returned by Win32 APIs.
            unsafe { LocalFree(self.0 as HLOCAL) };
        }
    }

    fn last_error() -> io::Error {
        // SAFETY: GetLastError has no preconditions.
        io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(Some(0)).collect()
    }

    fn local_wide_to_string(mem: &LocalMemory) -> io::Result<String> {
        // SAFETY: Win32 returned a live, null-terminated UTF-16 string owned by `mem`.
        let value = unsafe {
            let ptr = mem.0.cast::<u16>();
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            OsString::from_wide(std::slice::from_raw_parts(ptr, len))
        };
        value
            .into_string()
            .map_err(|_| io::Error::other("SID không phải UTF-16 hợp lệ"))
    }

    fn descriptor_from_sddl(sddl: &str) -> io::Result<LocalMemory> {
        let sddl = sddl.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let mut descriptor = null_mut();
        // SAFETY: sddl is null-terminated and descriptor is writable output storage.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(last_error());
        }
        Ok(LocalMemory(descriptor.cast::<c_void>()))
    }

    fn descriptor_dacl(descriptor: &LocalMemory) -> io::Result<*mut ACL> {
        let mut present = 0;
        let mut dacl: *mut ACL = null_mut();
        let mut defaulted = 0;
        // SAFETY: descriptor is valid and the output pointers are writable.
        if unsafe {
            GetSecurityDescriptorDacl(descriptor.0.cast(), &mut present, &mut dacl, &mut defaulted)
        } == 0
        {
            return Err(last_error());
        }
        if present == 0 || dacl.is_null() {
            return Err(io::Error::other("Bộ mô tả bảo mật không có DACL"));
        }
        Ok(dacl)
    }

    pub fn current_user_sid() -> io::Result<String> {
        let mut token: HANDLE = null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo-handle and token points to writable storage.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(last_error());
        }
        let token = Handle(token);
        let mut needed = 0u32;
        // SAFETY: This first call requests only the required size with a null output buffer.
        unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut needed) };
        if needed == 0 {
            return Err(last_error());
        }
        let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
        let mut buffer = vec![0usize; words];
        // SAFETY: buffer is aligned and has at least `needed` writable bytes.
        if unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast::<c_void>(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(last_error());
        }
        // SAFETY: successful TokenUser retrieval places a TOKEN_USER at the start of the buffer.
        let token_user = unsafe { &*(buffer.as_ptr().cast::<TOKEN_USER>()) };
        let sid = token_user.User.Sid;
        let mut sid_text = null_mut();
        // SAFETY: sid points into the live token-information buffer and sid_text is writable.
        if unsafe { ConvertSidToStringSidW(sid, &mut sid_text) } == 0 {
            return Err(last_error());
        }
        let sid_text = LocalMemory(sid_text.cast::<c_void>());
        local_wide_to_string(&sid_text)
    }

    fn apply_sddl(path: &Path, sddl: &str) -> io::Result<()> {
        let descriptor = descriptor_from_sddl(sddl)?;
        let dacl = descriptor_dacl(&descriptor)?;
        let path = wide(path.as_os_str());
        // SAFETY: path is null-terminated, dacl belongs to the live descriptor, and null owner/group
        // pointers ensure this call changes only the DACL and its protected state.
        let status = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null(),
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }

    fn apply_dacl(path: &Path, directory: bool) -> io::Result<()> {
        let sid = current_user_sid()?;
        let inherit = if directory { "OICI" } else { "" };
        let sddl = format!("D:P(A;{inherit};FA;;;{sid})(A;{inherit};FA;;;SY)");
        apply_sddl(path, &sddl)
    }

    pub fn ensure_private_dir(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)?;
        apply_dacl(path, true)
    }

    pub fn prepare_private_file(path: &Path) -> io::Result<std::fs::File> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        apply_dacl(path, false)?;
        file.set_len(0)?;
        Ok(file)
    }

    #[cfg(test)]
    #[derive(Debug)]
    pub struct AceInfo {
        pub ace_type: u8,
        pub flags: u8,
        pub mask: u32,
        pub sid: Option<String>,
    }

    #[cfg(test)]
    #[derive(Debug)]
    pub struct DaclInfo {
        pub protected: bool,
        pub aces: Vec<AceInfo>,
    }

    #[cfg(test)]
    pub fn inspect_dacl(path: &Path) -> io::Result<DaclInfo> {
        let path_wide = wide(path.as_os_str());
        let mut descriptor = null_mut();
        // SAFETY: path is null-terminated, output pointers are writable, and unused outputs are null.
        let status = unsafe {
            GetNamedSecurityInfoW(
                path_wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let descriptor = LocalMemory(descriptor.cast::<c_void>());
        let mut control = 0u16;
        let mut revision = 0u32;
        // SAFETY: descriptor is a valid descriptor returned by GetNamedSecurityInfoW.
        if unsafe { GetSecurityDescriptorControl(descriptor.0.cast(), &mut control, &mut revision) }
            == 0
        {
            return Err(last_error());
        }
        let dacl = descriptor_dacl(&descriptor)?;
        // SAFETY: dacl points to a valid ACL owned by descriptor.
        let count = unsafe { (*dacl).AceCount };
        let mut aces = Vec::with_capacity(count as usize);
        for index in 0..count {
            let mut ace = null_mut();
            // SAFETY: dacl is valid and index is bounded by its AceCount.
            if unsafe { windows_sys::Win32::Security::GetAce(dacl, index as u32, &mut ace) } == 0 {
                return Err(last_error());
            }
            // SAFETY: GetAce returned a pointer to an ACE in the valid ACL.
            let header = unsafe { &*(ace.cast::<windows_sys::Win32::Security::ACE_HEADER>()) };
            let (mask, sid) = if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
                // SAFETY: type is ACCESS_ALLOWED_ACE_TYPE, so this ACE has the documented layout.
                let allowed = unsafe { &*(ace.cast::<ACCESS_ALLOWED_ACE>()) };
                let sid_ptr = std::ptr::addr_of!(allowed.SidStart).cast_mut().cast();
                let mut sid_text = null_mut();
                // SAFETY: SidStart points at the embedded SID bytes in this ACE.
                if unsafe { ConvertSidToStringSidW(sid_ptr, &mut sid_text) } == 0 {
                    return Err(last_error());
                }
                let sid_text = LocalMemory(sid_text.cast::<c_void>());
                let sid = local_wide_to_string(&sid_text).ok();
                (allowed.Mask, sid)
            } else {
                (0, None)
            };
            aces.push(AceInfo {
                ace_type: header.AceType,
                flags: header.AceFlags,
                mask,
                sid,
            });
        }
        Ok(DaclInfo {
            protected: control & SE_DACL_PROTECTED != 0,
            aces,
        })
    }

    #[cfg(test)]
    pub fn set_test_dacl(path: &Path, directory: bool, include_everyone: bool) -> io::Result<()> {
        let sid = current_user_sid()?;
        let inherit = if directory { "OICI" } else { "" };
        let everyone = if include_everyone { "(A;;FR;;;WD)" } else { "" };
        let sddl = format!("D:P(A;{inherit};FA;;;{sid})(A;{inherit};FA;;;SY){everyone}");
        apply_sddl(path, &sddl)
    }

    #[cfg(test)]
    pub const fn file_all_access() -> u32 {
        FILE_ALL_ACCESS
    }

    #[cfg(test)]
    pub const fn access_allowed_ace_type() -> u8 {
        ACCESS_ALLOWED_ACE_TYPE
    }

    #[cfg(test)]
    pub const fn inherit_flags() -> u8 {
        OBJECT_INHERIT_ACE as u8 | CONTAINER_INHERIT_ACE as u8
    }

    #[cfg(test)]
    pub const fn inherited_flag() -> u8 {
        INHERITED_ACE as u8
    }
}

#[cfg(windows)]
pub use windows::{ensure_private_dir, prepare_private_file};
