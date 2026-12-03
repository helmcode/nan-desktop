//! Owner-only access on Windows: the counterpart of the Unix side's `0700`
//! directory, `0600` files and peer uid check (SPEC §4.1, §4.5.5).
//!
//! Every named pipe instance, the native host directory and
//! `connection.json` get a PROTECTED DACL (nothing inherited from the
//! parent) with exactly ONE entry: full access for the current user's SID.
//! No Everyone, no Administrators, no other local user. The directory's
//! entry is inheritable, so whatever the app writes inside starts private
//! too.
//!
//! The SDDL strings are plain text, tested on every platform; the Win32
//! calls exist only on Windows and are tested on Windows CI.

/// What an owner-only DACL protects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Object {
    /// A named pipe instance.
    Pipe,
    /// A directory: its entry is inherited by files and dirs created in it.
    Dir,
    /// A file.
    File,
}

/// SDDL of a protected DACL that gives `sid` full access and nobody else
/// anything.
pub fn owner_only_sddl(sid: &str, object: Object) -> String {
    let (inheritance, rights) = match object {
        Object::Pipe => ("", "GA"),
        Object::Dir => ("OICI", "FA"),
        Object::File => ("", "FA"),
    };
    format!("D:P(A;{inheritance};{rights};;;{sid})")
}

#[cfg(windows)]
pub use win::{SecurityDescriptor, current_user_sid, restrict_path};

#[cfg(windows)]
mod win {
    use std::io;
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Path;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree, WIN32_ERROR};
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::{BOOL, PCWSTR, PWSTR};

    use super::{Object, owner_only_sddl};

    pub(crate) fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain(Some(0)).collect()
    }

    pub(crate) fn win32(code: WIN32_ERROR) -> io::Result<()> {
        if code.0 == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code.0 as i32))
        }
    }

    /// The SID of the user this process runs as, as `S-1-5-21-…`.
    pub fn current_user_sid() -> io::Result<String> {
        let mut token = HANDLE::default();
        // SAFETY: GetCurrentProcess returns a pseudo handle; `token` is a
        // valid out pointer and is closed below.
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
        let sid = token_user_sid(token);
        // SAFETY: `token` was opened above and is closed exactly once.
        let _ = unsafe { CloseHandle(token) };
        sid
    }

    fn token_user_sid(token: HANDLE) -> io::Result<String> {
        let mut len = 0u32;
        // SAFETY: a size query (no buffer); it "fails" with the size needed.
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut len) };
        // u64 words: TOKEN_USER needs pointer alignment.
        let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: `buffer` holds at least `len` bytes, suitably aligned.
        unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                Some(buffer.as_mut_ptr().cast()),
                len,
                &mut len,
            )
        }?;
        // SAFETY: the call above filled `buffer` with a TOKEN_USER whose SID
        // points into the same buffer, alive for this whole function.
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        let mut text = PWSTR::null();
        // SAFETY: valid SID; `text` receives a LocalAlloc'd string freed below.
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }?;
        // SAFETY: `text` is the NUL-terminated string Windows just returned.
        let sid = unsafe { text.to_string() }.map_err(io::Error::other);
        // SAFETY: allocated by ConvertSidToStringSidW with LocalAlloc.
        unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
        sid
    }

    /// A security descriptor Windows allocated (freed on drop).
    pub struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

    impl SecurityDescriptor {
        pub fn owner_only(sid: &str, object: Object) -> io::Result<Self> {
            let sddl = wide(owner_only_sddl(sid, object));
            let mut descriptor = PSECURITY_DESCRIPTOR::default();
            // SAFETY: `sddl` is NUL-terminated; `descriptor` receives a
            // LocalAlloc'd descriptor owned by the returned value.
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(sddl.as_ptr()),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    None,
                )
            }?;
            Ok(Self(descriptor))
        }

        /// Attributes pointing at this descriptor: valid while `self` is.
        pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
            SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.0.0,
                bInheritHandle: BOOL(0),
            }
        }

        fn dacl(&self) -> io::Result<*mut ACL> {
            let (mut present, mut defaulted) = (BOOL(0), BOOL(0));
            let mut dacl: *mut ACL = std::ptr::null_mut();
            // SAFETY: `self.0` is a valid descriptor; out pointers are local.
            unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) }?;
            if present.as_bool() && !dacl.is_null() {
                Ok(dacl)
            } else {
                Err(io::Error::other("owner-only descriptor has no DACL"))
            }
        }
    }

    impl Drop for SecurityDescriptor {
        fn drop(&mut self) {
            // SAFETY: allocated by
            // ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
        }
    }

    /// Replace the DACL of the file or directory at `path` with the
    /// owner-only one (protected: inherited entries are dropped).
    pub fn restrict_path(path: &Path, sid: &str, object: Object) -> io::Result<()> {
        let descriptor = SecurityDescriptor::owner_only(sid, object)?;
        let dacl = descriptor.dacl()?;
        let name = wide(path);
        // SAFETY: `name` is NUL-terminated; `dacl` lives in `descriptor`,
        // alive for the call.
        win32(unsafe {
            SetNamedSecurityInfoW(
                PCWSTR(name.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(dacl.cast_const()),
                None,
            )
        })
    }
}

/// Test helpers: read back an object's DACL structurally (Windows only).
/// SIDs are compared in binary with `EqualSid`, never as SDDL text, which
/// may print well-known accounts as aliases such as `LA`.
#[cfg(all(windows, test))]
pub mod inspect {
    use std::ffi::c_void;
    use std::io;
    use std::path::Path;

    use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertStringSidToSidW, GetNamedSecurityInfoW, GetSecurityInfo, SE_FILE_OBJECT,
        SE_KERNEL_OBJECT,
    };
    use windows::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
        GetSecurityDescriptorControl, INHERITED_ACE, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    };
    use windows::core::PCWSTR;

    use super::test_support::{Ace, Dacl};
    use super::win::{current_user_sid, wide, win32};

    /// `ACCESS_ALLOWED_ACE_TYPE` and `ACCESS_DENIED_ACE_TYPE`: the two entry
    /// types laid out as header, mask, SID.
    const ACCESS_ALLOWED: u8 = 0;
    const ACCESS_DENIED: u8 = 1;

    /// Memory Windows allocated with LocalAlloc, freed on drop.
    struct Local(*mut c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: allocated by the Windows call that returned it.
            unsafe { LocalFree(Some(HLOCAL(self.0))) };
        }
    }

    /// Walk `dacl`, which lives inside `descriptor` (freed here).
    fn read(descriptor: PSECURITY_DESCRIPTOR, dacl: *mut ACL) -> io::Result<Dacl> {
        let _descriptor = Local(descriptor.0);
        if dacl.is_null() {
            // A NULL DACL grants everyone everything.
            return Err(io::Error::other("no DACL"));
        }
        let (mut control, mut revision) = (0u16, 0u32);
        // SAFETY: `descriptor` is valid; out pointers are local.
        unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) }?;
        let user = wide(current_user_sid()?);
        let mut sid = PSID::default();
        // SAFETY: `user` is NUL-terminated; `sid` is freed by the guard.
        unsafe { ConvertStringSidToSidW(PCWSTR(user.as_ptr()), &mut sid) }?;
        let _sid = Local(sid.0);
        // SAFETY: `dacl` is non-null and points into `descriptor`.
        let count = unsafe { (*dacl).AceCount };
        let mut aces = Vec::with_capacity(count.into());
        for index in 0..u32::from(count) {
            let mut ace: *mut c_void = std::ptr::null_mut();
            // SAFETY: `index` < AceCount; `ace` points into the DACL.
            unsafe { GetAce(dacl, index, &mut ace) }?;
            // SAFETY: every entry starts with an ACE_HEADER.
            let header = unsafe { &*ace.cast::<ACE_HEADER>() };
            let current_user = matches!(header.AceType, ACCESS_ALLOWED | ACCESS_DENIED) && {
                // SAFETY: allow and deny entries are header, mask, SID.
                let start = unsafe { &raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart };
                // SAFETY: both are valid SIDs.
                unsafe { EqualSid(PSID(start.cast()), sid) }.is_ok()
            };
            aces.push(Ace {
                allow: header.AceType == ACCESS_ALLOWED,
                inherited: u32::from(header.AceFlags) & INHERITED_ACE.0 != 0,
                current_user,
            });
        }
        Ok(Dacl {
            protected: control & SE_DACL_PROTECTED.0 != 0,
            aces,
        })
    }

    /// The DACL of a file or directory.
    pub fn path_dacl(path: &Path) -> io::Result<Dacl> {
        let name = wide(path);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated; the rest are out pointers.
        win32(unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(name.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut dacl),
                None,
                &mut descriptor,
            )
        })?;
        read(descriptor, dacl)
    }

    /// The DACL of a kernel object (a pipe instance).
    pub fn handle_dacl(handle: std::os::windows::io::RawHandle) -> io::Result<Dacl> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: `handle` is a live handle owned by the caller.
        win32(unsafe {
            GetSecurityInfo(
                HANDLE(handle),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut dacl),
                None,
                Some(&mut descriptor),
            )
        })?;
        read(descriptor, dacl)
    }
}

/// Test-only types and helpers for inspecting DACLs; shared with the
/// tests in `ipc`.
#[cfg(test)]
pub(crate) mod test_support {
    /// One access entry, as the owner-only check sees it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Ace {
        pub allow: bool,
        pub inherited: bool,
        /// The entry's SID equals the current user's (binary comparison).
        pub current_user: bool,
    }

    /// A DACL, structurally.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Dacl {
        /// Inheritance from the parent is blocked.
        pub protected: bool,
        pub aces: Vec<Ace>,
    }

    /// The single entry an owner-only DACL has.
    pub const OWNER: Ace = Ace {
        allow: true,
        inherited: false,
        current_user: true,
    };

    /// Protected, with exactly one explicit allow for the current user.
    pub fn is_owner_only(dacl: &Dacl) -> bool {
        dacl.protected && dacl.aces == [OWNER]
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{Ace, Dacl, OWNER, is_owner_only};
    use super::*;

    const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-512";

    #[test]
    fn owner_only_sddl_is_protected_and_names_only_the_owner() {
        assert_eq!(
            owner_only_sddl(SID, Object::Pipe),
            format!("D:P(A;;GA;;;{SID})")
        );
        assert_eq!(
            owner_only_sddl(SID, Object::File),
            format!("D:P(A;;FA;;;{SID})")
        );
        // Created inside the dir: inherits the owner-only entry.
        assert_eq!(
            owner_only_sddl(SID, Object::Dir),
            format!("D:P(A;OICI;FA;;;{SID})")
        );
    }

    #[test]
    fn the_owner_only_check_rejects_extra_or_inherited_entries() {
        let dacl = |protected, aces: &[Ace]| Dacl {
            protected,
            aces: aces.to_vec(),
        };
        let everyone = Ace {
            current_user: false,
            ..OWNER
        };
        assert!(is_owner_only(&dacl(true, &[OWNER])));
        // Not protected: the parent's entries flow in.
        assert!(!is_owner_only(&dacl(false, &[OWNER])));
        assert!(!is_owner_only(&dacl(true, &[])));
        assert!(!is_owner_only(&dacl(true, &[OWNER, everyone])));
        assert!(!is_owner_only(&dacl(true, &[everyone])));
        let deny = Ace {
            allow: false,
            ..OWNER
        };
        assert!(!is_owner_only(&dacl(true, &[deny])));
        let inherited = Ace {
            inherited: true,
            ..OWNER
        };
        assert!(!is_owner_only(&dacl(true, &[inherited])));
    }

    #[cfg(windows)]
    #[test]
    fn a_restricted_dir_and_file_grant_only_the_current_user() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("native-host");
        std::fs::create_dir(&private).unwrap();
        restrict_path(&private, &sid, Object::Dir).unwrap();
        let dacl = inspect::path_dacl(&private).unwrap();
        assert!(is_owner_only(&dacl), "{dacl:?}");
        // A file created inside inherits only the owner-only entry...
        let file = private.join("connection.json");
        std::fs::write(&file, b"{}").unwrap();
        let born = inspect::path_dacl(&file).unwrap();
        let inherited = Ace {
            inherited: true,
            ..OWNER
        };
        assert_eq!(born.aces, [inherited], "{born:?}");
        // ...and restricting it makes it explicit and protected.
        restrict_path(&file, &sid, Object::File).unwrap();
        let dacl = inspect::path_dacl(&file).unwrap();
        assert!(is_owner_only(&dacl), "{dacl:?}");
    }
}
