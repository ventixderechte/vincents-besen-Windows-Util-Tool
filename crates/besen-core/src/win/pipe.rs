//! A named pipe for exactly one client. The creating side waits with a time limit and notices when
//! the other process ends, so a crashed worker cannot block it.

use super::elevate::Process;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree,
            WAIT_OBJECT_0, WIN32_ERROR,
        },
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile,
            SECURITY_IDENTIFICATION, WriteFile,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
                GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_BYTE, PIPE_WAIT,
            },
            Threading::{CreateEventW, WaitForMultipleObjects},
        },
    },
    core::{HSTRING, PCWSTR},
};

const NAME_DIGITS: usize = 32;
const BUFFER: u32 = 64 * 1024;

/// Random part of a pipe name. Only this part is ever passed on, never a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipeName(String);

impl PipeName {
    /// # Errors
    /// Fails if Windows has no random numbers.
    pub fn random() -> io::Result<Self> {
        let mut bytes = [0u8; NAME_DIGITS / 2];
        // SAFETY: the buffer is live and passed with its real length.
        unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
            .ok()
            .map_err(io::Error::from)?;
        Ok(Self(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    /// Accepts only what [`PipeName::random`] produces.
    pub fn parse(text: &str) -> Option<Self> {
        let digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        (text.len() == NAME_DIGITS && text.bytes().all(digit)).then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn path(&self) -> String {
        format!(r"\\.\pipe\VincentsBesen-{}", self.0)
    }
}

/// Who may connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clients {
    /// Processes that run with administrator rights. In the token of a normal process of an
    /// administrator the group only counts for denying, so such a process has no access.
    Administrators,
    /// Needed to try the worker without administrator rights. Not part of release builds.
    #[cfg(any(test, debug_assertions))]
    SameUser,
}

/// Memory of a security descriptor that Windows allocated.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows with LocalAlloc, freed exactly once.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

fn plain(error: windows::core::Error) -> io::Error {
    match WIN32_ERROR::from_error(&error) {
        Some(code) => io::Error::from_raw_os_error(code.0 as i32),
        None => error.into(),
    }
}

/// The side that creates the pipe.
#[derive(Debug)]
pub struct Server {
    pipe: OwnedHandle,
    event: OwnedHandle,
    client: Option<Process>,
    limit: Duration,
}

impl Server {
    /// `limit` applies to every single wait.
    ///
    /// # Errors
    /// Fails if a pipe with this name exists already.
    pub fn create(name: &PipeName, clients: Clients, limit: Duration) -> io::Result<Self> {
        let rights = HSTRING::from(match clients {
            Clients::Administrators => "D:P(A;;GRGW;;;BA)",
            #[cfg(any(test, debug_assertions))]
            Clients::SameUser => "D:P(A;;GRGW;;;OW)",
        });
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the string is NUL-terminated and `descriptor` is live.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &rights,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(plain)?;
        let descriptor = Descriptor(descriptor);
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0.0,
            bInheritHandle: false.into(),
        };
        // SAFETY: name and attributes outlive the call.
        let pipe = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name.path()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                BUFFER,
                BUFFER,
                0,
                Some(&attributes),
            )
        };
        if pipe.is_invalid() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the handle is valid and owned by nobody else.
        let pipe = unsafe { OwnedHandle::from_raw_handle(pipe.0) };
        // SAFETY: no attributes and no name.
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(plain)?;
        Ok(Self {
            pipe,
            // SAFETY: the handle is valid and owned by nobody else.
            event: unsafe { OwnedHandle::from_raw_handle(event.0) },
            client: None,
            limit,
        })
    }

    /// Waits until exactly this process has connected.
    ///
    /// # Errors
    /// Fails if the process ends, takes too long or somebody else connects.
    pub fn accept(&mut self, process: Process) -> io::Result<()> {
        let expected = process.id();
        self.client = Some(process);
        let pipe = self.pipe();
        // SAFETY: the pipe is open; `wait` keeps the OVERLAPPED alive until the end.
        match self.wait(|overlapped| unsafe { ConnectNamedPipe(pipe, Some(overlapped)) }) {
            Err(e) if e.raw_os_error() != Some(ERROR_PIPE_CONNECTED.0 as i32) => return Err(e),
            _ => {}
        }
        let mut actual = 0;
        // SAFETY: the pipe is open and `actual` is live.
        unsafe { GetNamedPipeClientProcessId(pipe, &mut actual) }.map_err(plain)?;
        if expected == 0 || actual != expected {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "another process has connected",
            ));
        }
        Ok(())
    }

    fn pipe(&self) -> HANDLE {
        HANDLE(self.pipe.as_raw_handle())
    }

    /// Starts an operation and waits for its end. It is never left running.
    fn wait(
        &self,
        start: impl FnOnce(*mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> io::Result<u32> {
        let Some(client) = &self.client else {
            return Err(io::ErrorKind::NotConnected.into());
        };
        let event = HANDLE(self.event.as_raw_handle());
        let mut overlapped = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        if let Err(error) = start(&mut overlapped)
            && error.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Err(plain(error));
        }
        let limit = u32::try_from(self.limit.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: both handles stay open during the call.
        let signal = unsafe { WaitForMultipleObjects(&[event, client.handle()], false, limit) };
        if signal != WAIT_OBJECT_0 {
            // It may have finished in the meantime, then there is nothing to cancel.
            // SAFETY: the operation belongs to this pipe and `overlapped` is live.
            if let Err(error) = unsafe { CancelIoEx(self.pipe(), Some(&overlapped)) } {
                tracing::debug!(%error, "nothing to cancel");
            }
        }
        let mut transferred = 0;
        // SAFETY: waits until Windows no longer uses `overlapped` and the buffer behind it.
        unsafe { GetOverlappedResult(self.pipe(), &overlapped, &mut transferred, true) }
            .map_err(plain)?;
        Ok(transferred)
    }
}

impl Read for Server {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let pipe = self.pipe();
        // SAFETY: `wait` returns only after the operation has ended, so the buffer outlives it.
        let result =
            self.wait(|overlapped| unsafe { ReadFile(pipe, Some(buffer), None, Some(overlapped)) });
        match result {
            Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE.0 as i32) => Ok(0),
            other => other.map(|n| n as usize),
        }
    }
}

impl Write for Server {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let pipe = self.pipe();
        // SAFETY: as in `read`.
        self.wait(|overlapped| unsafe { WriteFile(pipe, Some(buffer), None, Some(overlapped)) })
            .map(|n| n as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Connects to a pipe of this computer. The other side can find out who connects, but it cannot
/// act with the rights of this process.
///
/// # Errors
/// Fails if there is no such pipe or access is denied.
pub fn connect(name: &PipeName) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(name.path())
}

/// Program file of the process that created the pipe.
///
/// # Errors
/// Fails if the process has ended.
pub fn server_program(pipe: &File) -> io::Result<PathBuf> {
    let mut id = 0;
    // SAFETY: the pipe is open and `id` is live.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut id) }.map_err(plain)?;
    Process::open(id)?.program()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::elevate;

    const LIMIT: Duration = Duration::from_secs(10);

    #[test]
    fn only_generated_names_are_accepted() {
        let name = PipeName::random().unwrap();
        assert_ne!(name, PipeName::random().unwrap());
        assert_eq!(PipeName::parse(name.as_str()), Some(name));
        for bad in [
            "",
            "abc",
            r"..\..\0123456789abcdef0123456789",
            "0123456789ABCDEF0123456789ABCDEF",
            "0123456789abcdef0123456789abcdef0",
            "0123456789abcdef0123456789abcde/",
        ] {
            assert_eq!(PipeName::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn data_arrives_in_both_directions_and_the_end_is_noticed() {
        let name = PipeName::random().unwrap();
        let mut server = Server::create(&name, Clients::SameUser, LIMIT).unwrap();
        // Far more than the buffer of the pipe holds.
        let data: Vec<u8> = (0..1_000_000u32).map(|i| i as u8).collect();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut client = connect(&name).unwrap();
                assert_eq!(
                    server_program(&client).unwrap(),
                    Process::current().unwrap().program().unwrap()
                );
                let mut received = vec![0; data.len()];
                client.read_exact(&mut received).unwrap();
                client.write_all(&received).unwrap();
            });
            server.accept(Process::current().unwrap()).unwrap();
            server.write_all(&data).unwrap();
            let mut back = vec![];
            server.read_to_end(&mut back).unwrap();
            assert!(back == data);
        });
    }

    #[test]
    fn name_cannot_be_taken_twice() {
        let name = PipeName::random().unwrap();
        let _first = Server::create(&name, Clients::SameUser, LIMIT).unwrap();
        assert!(Server::create(&name, Clients::SameUser, LIMIT).is_err());
    }

    #[test]
    fn processes_without_administrator_rights_are_locked_out() {
        if elevate::is_elevated().unwrap() {
            eprintln!("übersprungen: der Test läuft mit Administratorrechten");
            return;
        }
        let name = PipeName::random().unwrap();
        let _server = Server::create(&name, Clients::Administrators, LIMIT).unwrap();
        let error = connect(&name).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn waiting_ends_with_the_time_limit_and_with_the_process() {
        let name = PipeName::random().unwrap();
        let mut server =
            Server::create(&name, Clients::SameUser, Duration::from_millis(50)).unwrap();
        assert!(server.accept(Process::current().unwrap()).is_err());

        let name = PipeName::random().unwrap();
        let mut server = Server::create(&name, Clients::SameUser, LIMIT).unwrap();
        let start = std::time::Instant::now();
        let system = crate::win::shell::known_folder(&crate::win::shell::FOLDERID_Windows).unwrap();
        let mut child = std::process::Command::new(system.join(r"System32\whoami.exe"))
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let process = Process::open(child.id()).unwrap();
        assert!(server.accept(process).is_err());
        assert!(start.elapsed() < LIMIT);
        child.wait().unwrap();
    }

    #[test]
    fn a_different_process_is_rejected() {
        let name = PipeName::random().unwrap();
        let mut server = Server::create(&name, Clients::SameUser, LIMIT).unwrap();
        let _client = connect(&name).unwrap();
        let system = crate::win::shell::known_folder(&crate::win::shell::FOLDERID_Windows).unwrap();
        // Waits for input that never comes, so it lives until its standard input is closed.
        let mut child = std::process::Command::new(system.join(r"System32\sort.exe"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let process = Process::open(child.id()).unwrap();
        let error = server.accept(process).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        drop(child.stdin.take());
        child.wait().unwrap();
    }
}
