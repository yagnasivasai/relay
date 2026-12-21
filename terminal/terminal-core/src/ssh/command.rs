use super::*;

pub struct CommandOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_status: Option<u32>,
    pub timed_out: bool,
    pub truncated: bool,
}

impl CommandOutput {
    fn append(target: &mut Vec<u8>, data: &[u8], limit: usize) -> bool {
        let keep = data.len().min(limit.saturating_sub(target.len()));
        target.extend_from_slice(&data[..keep]);
        keep != data.len()
    }
}

impl SshConnection {
    /// Runs an explicit, non-interactive command. Call from a background worker.
    /// The two streams are capped individually, but the channel is drained for the exit status.
    pub fn command_output(
        &self,
        command: &str,
        limit: Duration,
        bytes_per_stream: usize,
    ) -> Result<CommandOutput> {
        runtime()?.block_on(async {
            let mut channel = timeout(
                limit.min(Duration::from_secs(5)),
                self.0.peer.channel_open_session(),
            )
            .await
            .context("Opening SSH command channel timed out")??;
            let mut output = CommandOutput {
                stdout: Vec::new(),
                stderr: Vec::new(),
                exit_status: None,
                timed_out: false,
                truncated: false,
            };
            let result = timeout(limit, async {
                channel.exec(true, command).await?;
                channel.eof().await?;
                while let Some(message) = channel.wait().await {
                    match message {
                        ChannelMsg::Data { data } => {
                            output.truncated |=
                                CommandOutput::append(&mut output.stdout, &data, bytes_per_stream)
                        }
                        ChannelMsg::ExtendedData { data, .. } => {
                            output.truncated |=
                                CommandOutput::append(&mut output.stderr, &data, bytes_per_stream)
                        }
                        ChannelMsg::ExitStatus { exit_status } => {
                            output.exit_status = Some(exit_status)
                        }
                        ChannelMsg::Failure => bail!("SSH server refused the command"),
                        ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                Ok::<_, anyhow::Error>(())
            })
            .await;
            let _ = timeout(Duration::from_secs(1), channel.close()).await;
            if let Ok(result) = result {
                result?;
            } else {
                output.timed_out = true;
            }
            Ok(output)
        })
    }
}
