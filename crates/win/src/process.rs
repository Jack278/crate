//! Starting, containing and measuring processes.

use std::mem::size_of;
use std::path::{Path, PathBuf};

use windows::core::PWSTR;
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    CreateProcessW, GetCurrentProcess, GetCurrentThread, GetExitCodeProcess, GetProcessTimes,
    OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, ResumeThread, SetThreadPriority,
    TerminateProcess, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, STARTUPINFOW,
    THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END,
};

use crate::sync::{Handle, Waitable};
use crate::text::{from_wide, Wide};
use crate::Result;

/// A process we started.
pub struct Child {
    process: Handle,
    pub pid: u32,
}

impl Child {
    pub fn exit_code(&self) -> Option<u32> {
        let mut code = 0;
        // SAFETY: the handle is owned and open; `code` is a live local.
        unsafe { GetExitCodeProcess(self.process.raw(), &mut code) }.ok()?;
        Some(code)
    }
}

impl Waitable for Child {
    fn handle(&self) -> &Handle {
        &self.process
    }
}

/// Ends its processes when dropped, even if we crash. Programs that those
/// processes launch are not in the job, so the user's apps survive.
pub struct Job(Handle);

impl Job {
    pub fn new() -> Result<Self> {
        // SAFETY: an unnamed job with default security takes no pointers.
        let job = Handle::own(unsafe { CreateJobObjectW(None, None) }?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        // SAFETY: the pointer and size describe `limits`, whose type matches
        // the information class.
        unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }?;
        Ok(Self(job))
    }

    /// Start `exe` inside the job.
    pub fn spawn(&self, exe: &Path, args: &[&str]) -> Result<Child> {
        let mut line = format!("\"{}\"", exe.display());
        for a in args {
            line.push(' ');
            line.push_str(a);
        }
        // Suspended first, so it cannot run before it is in the job.
        let (child, thread) = create(&line, CREATE_SUSPENDED)?;
        // SAFETY: all three handles are owned and open.
        unsafe {
            if let Err(e) = AssignProcessToJobObject(self.0.raw(), child.process.raw()) {
                let _ = TerminateProcess(child.process.raw(), 1);
                return Err(e);
            }
            ResumeThread(thread.raw());
        }
        Ok(child)
    }
}

fn create(command_line: &str, flags: PROCESS_CREATION_FLAGS) -> Result<(Child, Handle)> {
    let mut line = Wide::new(command_line);
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: the command line is a writable NUL-terminated buffer, and both
    // structures are live locals. No handles are inherited.
    unsafe {
        CreateProcessW(
            None,
            Some(line.mut_ptr()),
            None,
            None,
            false,
            flags | CREATE_UNICODE_ENVIRONMENT,
            None,
            None,
            &startup,
            &mut info,
        )
    }?;
    Ok((
        Child {
            process: Handle::own(info.hProcess),
            pid: info.dwProcessId,
        },
        Handle::own(info.hThread),
    ))
}

/// Give way to everything else, disk access included, while `work` runs.
pub fn in_background<T>(work: impl FnOnce() -> T) -> T {
    // SAFETY: the pseudo handle is always valid. The end call undoes the begin
    // call on the same thread.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        let result = work();
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
        result
    }
}

/// Run a command line and let it go.
pub fn launch(command_line: &str) -> Result<u32> {
    create(command_line, PROCESS_CREATION_FLAGS(0)).map(|(child, _)| child.pid)
}

/// Run a command-line program without its black window.
pub fn launch_hidden(command_line: &str) -> Result<u32> {
    create(command_line, CREATE_NO_WINDOW).map(|(child, _)| child.pid)
}

/// Another Crate executable in the same folder as this one.
pub fn sibling(exe: &str) -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(exe))
}

/// Open Crate Settings at one of its pages.
pub fn open_settings(page: &str) -> Result<()> {
    let exe = sibling(crate_common::names::SETTINGS_EXE)?;
    launch(&format!("\"{}\" {page}", exe.display())).map(drop)
}

/// Open Crate's file manager, with its own arguments.
pub fn open_files(arguments: &[&str]) -> Result<()> {
    let exe = sibling(crate_common::names::FILES_EXE)?;
    let mut line = format!("\"{}\"", exe.display());
    for a in arguments {
        // A path like C:\ would otherwise end in \" and swallow the quote.
        let a = a.strip_suffix('\\').unwrap_or(a);
        line.push_str(&format!(" \"{a}\""));
    }
    launch(&line).map(drop)
}

fn windows_folder() -> PathBuf {
    std::env::var_os("SystemRoot")
        .unwrap_or_else(|| r"C:\Windows".into())
        .into()
}

/// The folder with the 64-bit programs of Windows. Windows 11 is always 64-bit,
/// and sends a 32-bit program that asks for System32 to another folder.
pub fn system_folder() -> PathBuf {
    let name = if cfg!(target_pointer_width = "32") {
        "Sysnative"
    } else {
        "System32"
    };
    windows_folder().join(name)
}

/// The real Explorer, by full path so nothing on PATH can stand in for it.
pub fn explorer_path() -> PathBuf {
    windows_folder().join("explorer.exe")
}

/// The part of Windows 11 that gives Store apps their windows. Explorer starts
/// it at sign-in, so without Explorer somebody else has to. Windows 10 and the
/// first versions of Windows 11 do not have it.
pub fn store_app_host() -> Option<PathBuf> {
    let host = system_folder().join("ShellAppRuntime.exe");
    host.is_file().then_some(host)
}

/// True when this process runs with administrator rights.
pub fn is_elevated() -> Result<bool> {
    let mut token = HANDLE::default();
    // SAFETY: the pseudo handle is always valid; `token` is a live out pointer.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    let token = Handle::own(token);
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    // SAFETY: the pointer and size describe `elevation`, whose type matches
    // the information class.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    }?;
    Ok(elevation.TokenIsElevated != 0)
}

pub(crate) fn open(pid: u32) -> Option<Handle> {
    // SAFETY: takes plain values. The handle is owned by the caller.
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .ok()
        .map(Handle::own)
}

/// End a process at once. It gets no chance to save anything.
pub fn end(pid: u32) -> Result<()> {
    // SAFETY: takes plain values. The handle is owned and closed here.
    unsafe {
        let process = Handle::own(OpenProcess(PROCESS_TERMINATE, false, pid)?);
        TerminateProcess(process.raw(), 1)
    }
}

/// The full path of a running process, if we may see it.
pub fn image_path(pid: u32) -> Option<PathBuf> {
    let process = open(pid)?;
    let mut buffer = vec![0u16; 32_768];
    let mut len = buffer.len() as u32;
    // SAFETY: `len` holds the capacity of `buffer` on entry.
    unsafe {
        QueryFullProcessImageNameW(
            process.raw(),
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    Some(from_wide(&buffer[..len as usize]).into())
}

/// Running processes as (id, executable name).
pub fn list() -> Vec<(u32, String)> {
    // SAFETY: takes plain values.
    let Ok(raw) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let snapshot = Handle::own(raw);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: `entry` is live with dwSize set, as both calls require.
    let mut more = unsafe { Process32FirstW(snapshot.raw(), &mut entry) }.is_ok();
    while more {
        found.push((entry.th32ProcessID, from_wide(&entry.szExeFile)));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.raw(), &mut entry) }.is_ok();
    }
    found
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    pub private_bytes: usize,
    pub working_set: usize,
    /// Kernel plus user time, in 100 ns units.
    pub cpu_100ns: u64,
}

pub fn usage(pid: u32) -> Option<Usage> {
    let process = open(pid)?;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: Windows documents that this call accepts the _EX structure when
    // its size is passed. All other pointers are live locals.
    unsafe {
        GetProcessMemoryInfo(process.raw(), (&raw mut memory).cast(), memory.cb).ok()?;
        GetProcessTimes(
            process.raw(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
        .ok()?;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some(Usage {
        private_bytes: memory.PrivateUsage,
        working_set: memory.WorkingSetSize,
        cpu_100ns: ticks(kernel) + ticks(user),
    })
}
