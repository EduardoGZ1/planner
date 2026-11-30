use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::io::FromRawHandle,
    ptr,
    sync::{OnceLock, mpsc},
    thread,
    time::Duration,
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE,
        GetLastError, INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING, PIPE_ACCESS_DUPLEX},
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
        },
        Threading::{CreateMutexW, OpenMutexW},
    },
};

use crate::task_cli::{self, Command, Pending, Response};

const PIPE_NAME: &str = "\\\\.\\pipe\\Daymark.Tasks.v1";
const INSTANCE_NAME: &str = "Local\\Daymark.MainInstance.v1";
static SERVER_STARTED: OnceLock<()> = OnceLock::new();

pub(crate) struct InstanceGuard(windows_sys::Win32::Foundation::HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub(crate) fn acquire_instance() -> Option<InstanceGuard> {
    let name: Vec<u16> = INSTANCE_NAME.encode_utf16().chain(Some(0)).collect();
    let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            CloseHandle(handle);
        }
        None
    } else {
        Some(InstanceGuard(handle))
    }
}

pub(crate) fn app_running() -> bool {
    let name: Vec<u16> = INSTANCE_NAME.encode_utf16().chain(Some(0)).collect();
    let handle = unsafe { OpenMutexW(0x0010_0000, 0, name.as_ptr()) };
    if handle.is_null() {
        return false;
    }
    unsafe {
        CloseHandle(handle);
    }
    true
}

pub(crate) fn start_server(sender: async_channel::Sender<Pending>) {
    SERVER_STARTED.get_or_init(|| {
        thread::Builder::new()
            .name("daymark-task-pipe".into())
            .spawn(move || server_loop(sender))
            .expect("start task command pipe");
    });
}

pub(crate) fn send(command: &Command) -> io::Result<Response> {
    let name: Vec<u16> = PIPE_NAME.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if WaitNamedPipeW(name.as_ptr(), 700) == 0 {
            return Err(io::Error::last_os_error());
        }
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut pipe = File::from_raw_handle(handle as _);
        let response =
            write_message(&mut pipe, command).and_then(|_| read_message::<Response>(&mut pipe));
        Ok(response.unwrap_or_else(|error| Response {
            ok: false,
            result: None,
            error: Some(error.to_string()),
        }))
    }
}

fn server_loop(sender: async_channel::Sender<Pending>) {
    let name: Vec<u16> = PIPE_NAME.encode_utf16().chain(Some(0)).collect();
    let descriptor_text: Vec<u16> = "D:P(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    loop {
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                descriptor_text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        let mut security = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                &mut security,
            )
        };
        unsafe {
            LocalFree(descriptor);
        }
        if handle == INVALID_HANDLE_VALUE {
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        let connected = unsafe {
            ConnectNamedPipe(handle, ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED
        };
        if !connected {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            continue;
        }
        let mut pipe = unsafe { File::from_raw_handle(handle as _) };
        let result = read_message::<Command>(&mut pipe).and_then(|command| {
            let (reply, receive) = mpsc::sync_channel(1);
            sender
                .send_blocking(Pending { command, reply })
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::BrokenPipe, "app command handler stopped")
                })?;
            receive
                .recv_timeout(Duration::from_secs(10))
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "app command timed out"))
        });
        let response = result.unwrap_or_else(|error| Response {
            ok: false,
            result: None,
            error: Some(error.to_string()),
        });
        let _ = write_message(&mut pipe, &response);
        unsafe {
            windows_sys::Win32::System::Pipes::DisconnectNamedPipe(handle);
        }
    }
}

fn read_message<T: serde::de::DeserializeOwned>(pipe: &mut File) -> io::Result<T> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let count = pipe.read(&mut chunk)?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "empty command",
            ));
        }
        let end = chunk[..count].iter().position(|byte| *byte == b'\n');
        let take = end.unwrap_or(count);
        if bytes.len() + take > task_cli::max_message_bytes() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "command too large",
            ));
        }
        bytes.extend_from_slice(&chunk[..take]);
        if end.is_some() {
            break;
        }
    }
    serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_message(pipe: &mut File, value: &impl serde::Serialize) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > task_cli::max_message_bytes() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "command too large",
        ));
    }
    bytes.push(b'\n');
    pipe.write_all(&bytes)?;
    pipe.flush()
}
