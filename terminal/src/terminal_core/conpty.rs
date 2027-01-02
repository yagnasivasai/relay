use super::{InitialScrollback, Session, Size, input, native_error, output, process_wait};
use bytes::Bytes;
use portable_pty::{CommandBuilder, win::conpty::ConPtySystem};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{FromRawHandle, IntoRawHandle, OwnedHandle},
    },
    ptr,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{io::AsyncReadExt, net::windows::named_pipe::NamedPipeServer, runtime::Runtime};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND,
        SECURITY_IDENTIFICATION,
    },
    System::Pipes::{CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS},
};

pub(super) fn open(
    command: CommandBuilder,
    size: Size,
    scrollback: InitialScrollback<'_>,
    transcript: Option<File>,
) -> anyhow::Result<Session> {
    let runtime = runtime()?;
    let (reader, output_handle) = output_pipe(runtime)?;
    let pair = ConPtySystem::default().openpty_with_output(size.pty(), output_handle)?;

    let (mut session, input_queue) = Session::new(size, scrollback);
    let (pending, incoming) = async_channel::bounded(8);
    let output = output::Output::new(&session, transcript, output::DirectoryTracking::Local);
    runtime.spawn(output::run_async(output, incoming));
    runtime.spawn(read_output(reader, pending));

    let writer = pair.master.take_writer().map_err(native_error)?;
    input::start(input_queue, writer, Arc::clone(&session.closing))?;
    let child = pair.slave.spawn_command(command).map_err(native_error)?;
    drop(pair.slave);
    session.killer = Some(child.clone_killer());
    *session.master.lock().unwrap() = Some(pair.master);
    process_wait::wait_for_exit(child, Arc::clone(&session.master))?;
    Ok(session)
}

fn runtime() -> io::Result<&'static Runtime> {
    static RUNTIME: OnceLock<io::Result<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("relay-conpty-output")
                .thread_keep_alive(Duration::from_secs(2))
                .enable_io()
                .build()
        })
        .as_ref()
        .map_err(|error| io::Error::new(error.kind(), error.to_string()))
}

fn output_pipe(runtime: &Runtime) -> io::Result<(NamedPipeServer, OwnedHandle)> {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let name = format!(r"\\.\pipe\relay-conpty-{:032x}", u128::from_ne_bytes(nonce));
    let wide_name = name.encode_utf16().chain([0]).collect::<Vec<_>>();

    // SAFETY: The pipe name is NUL-terminated. Null security attributes make
    // the handle non-inheritable and use the process's default security.
    let handle = unsafe {
        CreateNamedPipeW(
            wide_name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            output::CHUNK_BYTES as u32,
            0,
            ptr::null(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateNamedPipeW returned a new owned handle.
    let server = unsafe { OwnedHandle::from_raw_handle(handle) };
    // Open the synchronous client before registering the read end with Tokio.
    let writer = OpenOptions::new()
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(name)?;
    let _entered = runtime.enter();
    // SAFETY: The connected server handle was opened for overlapped reads and
    // has no prior I/O registration. Ownership transfers to Tokio.
    let reader = unsafe { NamedPipeServer::from_raw_handle(server.into_raw_handle())? };
    Ok((reader, writer.into()))
}

async fn read_output(mut reader: NamedPipeServer, pending: async_channel::Sender<Bytes>) {
    let mut buffer = [0; output::CHUNK_BYTES];
    // Child exit closes the pseudoconsole on a separate worker. Keep reading
    // through pipe EOF so the parser sees final bytes before ending the session.
    loop {
        let count = match reader.read(&mut buffer).await {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if pending
            .send(Bytes::copy_from_slice(&buffer[..count]))
            .await
            .is_err()
        {
            break;
        }
    }
}
