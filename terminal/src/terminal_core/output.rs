use super::{Session, State, shell_directory::DirectoryReport, transcript::Transcript};
use alacritty_terminal::vte::{
    Parser,
    ansi::{Processor, StdSyncHandler},
};
#[cfg(feature = "terminal-diagnostics")]
use std::time::{Duration, Instant};
use std::{
    fs::File,
    sync::{Arc, Mutex},
};

pub(super) const CHUNK_BYTES: usize = 8192;
const BATCH_BYTES: usize = 64 * 1024;
const BATCH_PACKETS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DirectoryTracking {
    Disabled,
    Remote,
    Local,
}

pub(super) struct Output {
    state: Arc<Mutex<State>>,
    updates: async_channel::Sender<()>,
    parser: Processor<StdSyncHandler>,
    directory_parser: Option<Parser>,
    directory: DirectoryReport,
    transcript: Option<Transcript>,
}

impl Output {
    pub(super) fn new(
        session: &Session,
        transcript: Option<File>,
        tracking: DirectoryTracking,
    ) -> Self {
        Self {
            state: session.state.clone(),
            updates: session.updates.clone(),
            parser: Processor::new(),
            directory_parser: (tracking != DirectoryTracking::Disabled).then(Parser::new),
            directory: DirectoryReport(None, tracking == DirectoryTracking::Local),
            transcript: transcript.map(Transcript::new),
        }
    }

    pub(super) fn advance(
        &mut self,
        bytes: &[u8],
        #[cfg(feature = "terminal-diagnostics")] read_elapsed: Duration,
    ) {
        if let Some(log) = &mut self.transcript
            && let Err(error) = log.record(bytes)
        {
            eprintln!("Could not write session transcript: {error}");
            self.transcript = None;
        }
        if let Some(parser) = &mut self.directory_parser {
            parser.advance(&mut self.directory, bytes);
        }
        #[cfg(feature = "terminal-diagnostics")]
        let lock_started = Instant::now();
        let mut state = self.state.lock().unwrap();
        #[cfg(feature = "terminal-diagnostics")]
        {
            state.diagnostics.lock_wait += lock_started.elapsed();
            state.diagnostics.read_time += read_elapsed;
        }
        #[cfg(feature = "terminal-diagnostics")]
        let start = Instant::now();
        self.parser.advance(&mut state.term, bytes);
        state.content_revision += 1;
        #[cfg(feature = "terminal-diagnostics")]
        {
            state.diagnostics.parse_time += start.elapsed();
            state.diagnostics.bytes_read += bytes.len() as u64;
            state.diagnostics.reads += 1;
        }
        if let Some(path) = self.directory.0.take() {
            state.shell_directory = Some(path);
        }
        state.revision += 1;
        drop(state);
        let _ = self.updates.try_send(());
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            self.parser.stop_sync(&mut state.term);
            state.ended = true;
            state.revision += 1;
        }
        let _ = self.updates.try_send(());
        self.updates.close();
    }
}

/// Keep the I/O runtime free of terminal grid locks and synchronous log
/// writes. Idle sessions hold no worker, and bounded batches leave other
/// sessions an opportunity to parse their output between bursts.
pub(super) async fn run_async(output: Output, inbound: async_channel::Receiver<bytes::Bytes>) {
    static WORKERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let mut output = Box::new(output);
    loop {
        #[cfg(feature = "terminal-diagnostics")]
        let read_started = Instant::now();
        let first = inbound.recv().await;
        #[cfg(feature = "terminal-diagnostics")]
        let mut read_elapsed = read_started.elapsed();
        let Ok(permit) = WORKERS.acquire().await else {
            break;
        };
        let Ok(first) = first else {
            // Finishing a synchronized VT update can also parse buffered
            // output and acquire the grid lock, so finalize on a worker.
            let _ = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                drop(output);
            })
            .await;
            return;
        };
        let pending = inbound.clone();
        let parsed = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut buffer = [0; CHUNK_BYTES];
            let mut filled = 0;
            let mut received = 0;
            let mut packet = first;
            for number in 1..=BATCH_PACKETS {
                received += packet.len();
                let mut bytes = packet.as_ref();
                while !bytes.is_empty() {
                    let count = bytes.len().min(buffer.len() - filled);
                    buffer[filled..filled + count].copy_from_slice(&bytes[..count]);
                    filled += count;
                    bytes = &bytes[count..];
                    if filled == buffer.len() {
                        output.advance(
                            &buffer,
                            #[cfg(feature = "terminal-diagnostics")]
                            std::mem::take(&mut read_elapsed),
                        );
                        filled = 0;
                    }
                }
                if received >= BATCH_BYTES || number == BATCH_PACKETS {
                    break;
                }
                let Ok(next) = pending.try_recv() else { break };
                packet = next;
            }
            if filled > 0 {
                output.advance(
                    &buffer[..filled],
                    #[cfg(feature = "terminal-diagnostics")]
                    read_elapsed,
                );
            }
            output
        })
        .await;
        match parsed {
            Ok(next) => output = next,
            Err(error) => {
                eprintln!("Terminal parser stopped: {error}");
                return;
            }
        }
    }
}
