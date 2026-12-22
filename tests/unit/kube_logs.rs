use super::{Pod, TAIL_BYTES, Tail, parse_pods};

#[test]
fn builds_scoped_log_command_for_a_selected_container() {
    let pods = parse_pods("cluster one", b"ops\tweb-1\tmain sidecar \n");
    assert_eq!(pods.len(), 2);
    let command = pods[1].command("kubectl", None);
    let args = command
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        args,
        [
            "--context=cluster one",
            "--namespace=ops",
            "logs",
            "--follow",
            "--tail=100",
            "--timestamps",
            "--container=sidecar",
            "pod/web-1"
        ]
    );
    assert_eq!(
        pods[0],
        Pod {
            context: "cluster one".into(),
            namespace: "ops".into(),
            name: "web-1".into(),
            container: "main".into()
        }
    );
    assert!(parse_pods("cluster", b"ops\t--bad\tmain\n").is_empty());
}

#[test]
fn pod_output_is_bounded_and_keeps_the_latest_bytes() {
    let mut tail = Tail::default();
    tail.append(b"old\n");
    tail.append(&vec![b'x'; TAIL_BYTES + 10]);
    tail.append(b"\nnew\n");
    assert_eq!(tail.text.len(), TAIL_BYTES);
    let output = tail.updated().unwrap();
    assert!(output.starts_with("[Earlier output discarded]"));
    assert!(output.ends_with("\nnew\n"));
    assert!(!output.contains("old"));
    assert!(tail.updated().is_none());
}

#[tokio::test]
async fn stopping_one_follow_process_leaves_the_other_running() -> anyhow::Result<()> {
    use super::{Update, follow};
    use anyhow::Context as _;
    use std::{io::Write, process::Command, sync::mpsc, thread, time::Duration};

    const MARKER_ENV: &str = "RELAY_TEST_LOG_STREAM_MARKER";
    const CONTINUE_ENV: &str = "RELAY_TEST_LOG_STREAM_CONTINUE";
    const TIMEOUT: Duration = Duration::from_secs(20);

    if let Some(marker) = std::env::var_os(MARKER_ENV) {
        let marker = marker.to_string_lossy();
        let signal = std::path::PathBuf::from(
            std::env::var_os(CONTINUE_ENV).context("Missing log fixture signal path")?,
        );
        let mut output = std::io::stdout().lock();
        writeln!(output, "{marker}:ready")?;
        output.flush()?;
        while !signal.try_exists()? {
            thread::sleep(Duration::from_millis(20));
        }
        writeln!(output, "{marker}:continued")?;
        output.flush()?;
        loop {
            thread::park();
        }
    }

    async fn wait_for_output(
        updates: &async_channel::Receiver<Update>,
        expected: &str,
    ) -> anyhow::Result<()> {
        let mut output = String::new();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                match updates.recv().await? {
                    Update::Output(text) => {
                        output.push_str(&text);
                        if output.contains(expected) {
                            return Ok(());
                        }
                    }
                    Update::End(status, tail) => {
                        anyhow::bail!(
                            "Log stream ended before {expected}: {status}; tail: {tail:?}"
                        );
                    }
                }
            }
        })
        .await
        .with_context(|| format!("Timed out waiting for {expected}; output: {output:?}"))?
    }

    async fn expect_stopped(updates: &async_channel::Receiver<Update>) -> anyhow::Result<()> {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                if let Update::End(status, _) = updates.recv().await? {
                    assert_eq!(status.as_str(), "Stopped");
                    return Ok(());
                }
            }
        })
        .await
        .context("Timed out waiting for the log stream to stop")?
    }

    let dir = tempfile::tempdir()?;
    let signal = dir.path().join("continue");
    let executable = std::env::current_exe()?;
    let (_, module) = module_path!()
        .split_once("::")
        .context("Missing test module path")?;
    let test = format!("{module}::stopping_one_follow_process_leaves_the_other_running");
    let spawn = |marker: &str| {
        let mut command = Command::new(&executable);
        command
            .args(["--exact", &test, "--nocapture"])
            .env(MARKER_ENV, marker)
            .env(CONTINUE_ENV, &signal);
        let (stop, controller) = mpsc::channel();
        let (sender, updates) = async_channel::bounded(2);
        let worker = thread::spawn(move || follow(command, &controller, &sender));
        (stop, updates, worker)
    };

    let (stop_a, a, worker_a) = spawn("pod-a");
    let (stop_b, b, worker_b) = spawn("pod-b");
    wait_for_output(&a, "pod-a:ready").await?;
    wait_for_output(&b, "pod-b:ready").await?;

    stop_a.send(())?;
    expect_stopped(&a).await?;
    worker_a.join().expect("first worker")?;

    std::fs::write(signal, b"continue")?;
    wait_for_output(&b, "pod-b:continued").await?;
    stop_b.send(())?;
    expect_stopped(&b).await?;
    worker_b.join().expect("second worker")?;
    Ok(())
}
