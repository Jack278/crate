//! The pipe between the launcher and the indexer service.
//!
//! The service knows every file name on the computer, so it must not tell
//! people about files they cannot see. Only signed-in local users can open the
//! pipe, and each result is checked against that user's own rights.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::size_of;
use std::path::Path;

use windows::core::BOOL;
use windows::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    AccessCheck, IsWellKnownSid, RevertToSelf, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    DACL_SECURITY_INFORMATION, GENERIC_MAPPING, GROUP_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PRIVILEGE_SET, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_LIST_DIRECTORY, FILE_SHARE_NONE, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, ImpersonateNamedPipeClient,
    SetNamedPipeHandleState, WaitNamedPipeW, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

use crate::sync::Handle;
use crate::text::Wide;
use crate::{Error, Result};

/// Only the system can create or change the pipe. People signed in at this
/// computer can use it.
const ACCESS: &str = "D:P(A;;GA;;;SY)(A;;0x0012019b;;;IU)";
const MAX_CLIENTS: u32 = 16;
const MAX_REQUEST: usize = 1024;

/// A security descriptor that Windows allocated.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by the call that filled it, and freed once.
        unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

/// Who is on the other end of the pipe.
pub struct Caller {
    token: Handle,
    /// Folders already checked for this request.
    checked: RefCell<HashMap<String, bool>>,
}

impl Caller {
    fn of(pipe: &Handle) -> Result<Self> {
        let mut token = HANDLE::default();
        // SAFETY: `token` is a live out pointer. Impersonation is undone before
        // anything else happens, and failing to undo it ends the process
        // rather than carrying on as somebody else.
        unsafe {
            ImpersonateNamedPipeClient(pipe.raw())?;
            let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token);
            if RevertToSelf().is_err() {
                std::process::abort();
            }
            opened?;
        }
        Ok(Self {
            token: Handle::own(token),
            checked: RefCell::default(),
        })
    }

    /// Whether this user could have found `path` themselves, which means being
    /// allowed to list the folder it is in.
    pub fn can_see(&self, path: &str) -> bool {
        let Some(folder) = Path::new(path).parent() else {
            return false;
        };
        let folder = folder.to_string_lossy().into_owned();
        if let Some(&known) = self.checked.borrow().get(&folder) {
            return known;
        }
        let allowed = self.can_list(&folder).unwrap_or(false);
        self.checked.borrow_mut().insert(folder, allowed);
        allowed
    }

    fn can_list(&self, folder: &str) -> Result<bool> {
        // "C:" alone means the current folder on that drive.
        let folder = match folder.strip_suffix(':') {
            Some(_) => format!("{folder}\\"),
            None => folder.to_string(),
        };
        let folder = Wide::new(&folder);
        let mut raw = PSECURITY_DESCRIPTOR::default();
        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ.0,
            GenericWrite: FILE_GENERIC_WRITE.0,
            GenericExecute: FILE_GENERIC_EXECUTE.0,
            GenericAll: FILE_ALL_ACCESS.0,
        };
        let mut privileges = PRIVILEGE_SET::default();
        let mut size = size_of::<PRIVILEGE_SET>() as u32;
        let (mut granted, mut allowed) = (0, BOOL(0));
        // SAFETY: every pointer is to a live local with its size where needed,
        // and the descriptor is owned by the guard until the check is done.
        unsafe {
            GetNamedSecurityInfoW(
                folder.ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                &mut raw,
            )
            .ok()?;
            let descriptor = Descriptor(raw);
            AccessCheck(
                descriptor.0,
                self.token.raw(),
                FILE_LIST_DIRECTORY.0,
                &mapping,
                Some(&mut privileges),
                &mut size,
                &mut granted,
                &mut allowed,
            )?;
        }
        Ok(allowed.as_bool())
    }
}

/// Answer requests for ever, one thread per client.
pub fn serve(
    name: &str,
    answer: impl Fn(&[u8], &Caller) -> Option<Vec<u8>> + Send + Sync + Clone + 'static,
) -> Result<()> {
    let name = Wide::new(name);
    let access = Wide::new(ACCESS);
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `access` is live and the result is owned by the guard.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            access.ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }?;
    let descriptor = Descriptor(descriptor);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0 .0,
        bInheritHandle: BOOL(0),
    };
    let mut first = true;
    loop {
        // Claiming the first instance fails if another program already has the
        // name, so nobody can sit in front of the real service.
        use windows::Win32::Storage::FileSystem::FILE_FLAG_FIRST_PIPE_INSTANCE;
        let mut open = PIPE_ACCESS_DUPLEX;
        if std::mem::take(&mut first) {
            open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: the name, attributes and descriptor are live.
        let raw = unsafe {
            CreateNamedPipeW(
                name.ptr(),
                open,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_CLIENTS,
                64 * 1024,
                MAX_REQUEST as u32,
                0,
                Some(&attributes),
            )
        };
        if raw.is_invalid() {
            let error = Error::from_thread();
            if open.contains(FILE_FLAG_FIRST_PIPE_INSTANCE) {
                return Err(error);
            }
            // Every instance is busy. Wait for one to finish.
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        let pipe = Handle::own(raw);
        // SAFETY: the pipe is open. This sleeps until somebody connects.
        let connected = unsafe {
            ConnectNamedPipe(pipe.raw(), None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
        };
        if connected {
            let answer = answer.clone();
            std::thread::spawn(move || {
                let _ = converse(&pipe, answer);
                // SAFETY: the pipe is still open. Flushing lets the client
                // read the last reply before we hang up.
                unsafe {
                    let _ = FlushFileBuffers(pipe.raw());
                    let _ = DisconnectNamedPipe(pipe.raw());
                }
            });
        }
    }
}

fn converse(pipe: &Handle, answer: impl Fn(&[u8], &Caller) -> Option<Vec<u8>>) -> Result<()> {
    let mut request = [0u8; MAX_REQUEST];
    loop {
        // An oversized request is an error, which ends the conversation.
        let len = read(pipe, &mut request)?;
        // Windows only knows who the caller is once something has been read.
        let caller = Caller::of(pipe)?;
        let Some(reply) = answer(&request[..len], &caller) else {
            return Ok(());
        };
        write(pipe, &reply)?;
    }
}

fn read(pipe: &Handle, buffer: &mut [u8]) -> Result<usize> {
    let mut len = 0;
    // SAFETY: the buffer's length travels with it and `len` is a live local.
    unsafe { ReadFile(pipe.raw(), Some(buffer), Some(&mut len), None) }?;
    Ok(len as usize)
}

fn write(pipe: &Handle, bytes: &[u8]) -> Result<()> {
    let mut written = 0;
    // SAFETY: as in `read`.
    unsafe { WriteFile(pipe.raw(), Some(bytes), Some(&mut written), None) }
}

/// The launcher's end.
pub struct Client(Handle);

impl Client {
    /// Connect to the service, and make sure that it really is the service.
    pub fn connect(name: &str) -> Result<Self> {
        let name = Wide::new(name);
        let open = || {
            // The service may learn who we are but not act as us.
            // SAFETY: `name` is live and we own the handle that comes back.
            unsafe {
                CreateFileW(
                    name.ptr(),
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    None,
                )
            }
        };
        let raw = open().or_else(|e| {
            // All instances may be busy for a moment.
            // SAFETY: `name` is live.
            if unsafe { WaitNamedPipeW(name.ptr(), 100) }.as_bool() {
                open()
            } else {
                Err(e)
            }
        })?;
        let pipe = Handle::own(raw);
        if !owned_by_system(&pipe) {
            return Err(Error::new(
                windows::Win32::Foundation::E_ACCESSDENIED,
                "the pipe does not belong to the system",
            ));
        }
        let mode = PIPE_READMODE_MESSAGE;
        // SAFETY: `mode` is a live local.
        unsafe { SetNamedPipeHandleState(pipe.raw(), Some(&mode), None, None) }?;
        Ok(Self(pipe))
    }

    /// Send one request and wait for its reply.
    pub fn ask(&self, request: &[u8], most: usize) -> Result<Vec<u8>> {
        write(&self.0, request)?;
        let mut reply = vec![0u8; most];
        let len = read(&self.0, &mut reply)?;
        reply.truncate(len);
        Ok(reply)
    }
}

/// Ordinary programs cannot make a pipe that belongs to the system, so this
/// tells the real service from an impostor.
fn owned_by_system(pipe: &Handle) -> bool {
    let mut owner = PSID::default();
    let mut raw = PSECURITY_DESCRIPTOR::default();
    // SAFETY: out pointers are live locals. `owner` points into the descriptor,
    // which the guard keeps until after the checks.
    unsafe {
        let status = GetSecurityInfo(
            pipe.raw(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut raw),
        );
        if status.is_err() {
            return false;
        }
        let _descriptor = Descriptor(raw);
        IsWellKnownSid(owner, WinLocalSystemSid).as_bool()
            || IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
    }
}
