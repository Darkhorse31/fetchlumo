//! Windows access control for the browser integration's local pipe and token.

use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null_mut;

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::core::{BOOL, PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{LocalFree, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows_sys::Win32::Security::{
    GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, ACL, DACL_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const SDDL_REVISION_1: u32 = 1;
const SE_FILE_OBJECT: i32 = 1;

// Import the three Advapi32 functions used here. The complete authorization
// feature pulls in unrelated DLLs unavailable in the Windows GNU archives.
#[cfg_attr(
    target_env = "gnu",
    link(name = "advapi32.dll", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(not(target_env = "gnu"), link(name = "advapi32"))]
extern "system" {
    fn ConvertSidToStringSidW(sid: PSID, string_sid: *mut PWSTR) -> BOOL;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl: PCWSTR,
        revision: u32,
        descriptor: *mut PSECURITY_DESCRIPTOR,
        descriptor_size: *mut u32,
    ) -> BOOL;
    fn SetNamedSecurityInfoW(
        object_name: PCWSTR,
        object_type: i32,
        security_information: u32,
        owner: PSID,
        group: PSID,
        dacl: *const ACL,
        sacl: *const ACL,
    ) -> u32;
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // Both Windows security functions that allocate this memory require LocalFree.
        unsafe { LocalFree(self.0) };
    }
}

fn current_user_sid() -> io::Result<String> {
    let mut raw_token = null_mut();
    // The current process handle is a pseudohandle. Only the returned token is owned.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _token = unsafe { OwnedHandle::from_raw_handle(raw_token) };
    let mut len = 0;
    // Query the byte size first, then allocate at least that much with pointer alignment.
    if unsafe { GetTokenInformation(raw_token, TokenUser, null_mut(), 0, &mut len) } != 0
        || io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        || (len as usize) < size_of::<TOKEN_USER>()
    {
        return Err(io::Error::other("could not size the Windows account token"));
    }
    let mut words = vec![0_usize; (len as usize).div_ceil(size_of::<usize>())];
    let query = unsafe {
        GetTokenInformation(
            raw_token,
            TokenUser,
            words.as_mut_ptr().cast(),
            len,
            &mut len,
        )
    };
    if query == 0 {
        return Err(io::Error::last_os_error());
    }
    // The token buffer remains alive while Windows copies its SID into UTF-16.
    let user = unsafe { &*words.as_ptr().cast::<TOKEN_USER>() };
    let mut wide = null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut wide) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _sid = LocalAllocation(wide.cast());
    let mut units = 0;
    // ConvertSidToStringSidW returns a NUL-terminated string on success.
    unsafe {
        while *wide.add(units) != 0 {
            units += 1;
        }
        String::from_utf16(std::slice::from_raw_parts(wide, units))
            .map_err(|_| io::Error::other("invalid Windows account SID"))
    }
}

fn user_descriptor() -> io::Result<LocalAllocation> {
    let sid = current_user_sid()?;
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut descriptor = null_mut();
    // The parser allocates a self-relative descriptor that remains valid until LocalFree.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(LocalAllocation(descriptor))
}

pub fn create_browser_pipe(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let descriptor = user_descriptor()?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // Tokio uses these attributes during pipe creation. The descriptor outlives that call.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                name,
                (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
            )
    }
}

pub(crate) fn protect_token_file(path: &Path) -> io::Result<()> {
    let descriptor = user_descriptor()?;
    let mut present = 0;
    let mut defaulted = 0;
    let mut acl = null_mut();
    // The ACL returned here belongs to the descriptor. It stays live through the update.
    if unsafe { GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut acl, &mut defaulted) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    if present == 0 || acl.is_null() {
        return Err(io::Error::other(
            "missing Windows browser token access list",
        ));
    }
    let filename: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let code = unsafe {
        SetNamedSecurityInfoW(
            filename.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            acl,
            null_mut(),
        )
    };
    if code != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(())
}
