use super::*;

#[test]
fn placeholders_are_literal_argument_values() -> Result<()> {
    assert_eq!(
        substitute("%r@%h:%p%%", "dest;test", "2222", "user name")?,
        "user name@dest;test:2222%"
    );
    assert!(substitute("%x", "host", "22", "user").is_err());
    Ok(())
}
#[cfg(windows)]
#[tokio::test]
async fn windows_shell_proxy_expands_tokens_and_runs_pipeline() -> Result<()> {
    use tokio::io::AsyncReadExt;
    let system = PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot unavailable")?)
        .join("System32");
    let options = ProxyCommand {
        program: system.join("cmd.exe"),
        args: Vec::new(),
        shell: Some(format!(
            r#"echo %h:%p| "{}" /L /X "fixture:2222""#,
            system.join("findstr.exe").display()
        )),
    };
    assert!(options.spawn("bad&command", 2222, "user").is_err());
    let mut stream = options.spawn("fixture", 2222, "user")?;
    let mut output = String::new();
    tokio::time::timeout(super::super::DEADLINE, stream.read_to_string(&mut output)).await??;
    assert_eq!(output.trim(), "fixture:2222");
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn proxy_command_transports_binary_stdio_on_windows() -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let program = PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot unavailable")?)
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let options = ProxyCommand {
        program,
        shell: None,
        args: [
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::OpenStandardInput().CopyTo([Console]::OpenStandardOutput())",
        ]
        .map(str::to_owned)
        .into(),
    };
    let mut stream = options.spawn("127.0.0.1", 22, "test")?;
    let packet = [0, 200, 10, 13, 255];
    stream.write_all(&packet).await?;
    stream.shutdown().await?;
    let mut received = Vec::new();
    tokio::time::timeout(super::super::DEADLINE, stream.read_to_end(&mut received)).await??;
    assert_eq!(received, packet);
    Ok(())
}
