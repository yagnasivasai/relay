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

#[test]
fn stopping_one_follow_process_leaves_the_other_running() -> anyhow::Result<()> {
    use super::{Update, follow};
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    let spawn = |marker: &str| {
        let mut command = crate::kubernetes::command("powershell.exe", None);
        command.args(["-NoProfile","-NonInteractive","-Command",
            &format!("while ($true) {{ [Console]::WriteLine('{marker}'); Start-Sleep -Milliseconds 250 }}")]);
        let (stop, controller) = mpsc::channel();
        let (sender, updates) = async_channel::bounded(2);
        let worker = thread::spawn(move || follow(command, &controller, &sender));
        (stop, updates, worker)
    };
    let next = |updates: &async_channel::Receiver<Update>| -> anyhow::Result<Update> {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            match updates.try_recv() {
                Ok(update) => return Ok(update),
                Err(async_channel::TryRecvError::Closed) => {
                    anyhow::bail!("Log worker stopped without an update")
                }
                Err(async_channel::TryRecvError::Empty) if Instant::now() >= deadline => {
                    anyhow::bail!("Timed out waiting for logs")
                }
                Err(async_channel::TryRecvError::Empty) => thread::sleep(Duration::from_millis(25)),
            }
        }
    };
    let (stop_a, a, worker_a) = spawn("pod-a");
    let (stop_b, b, worker_b) = spawn("pod-b");
    assert!(matches!(next(&a)?,Update::Output(text) if text.contains("pod-a")));
    assert!(matches!(next(&b)?,Update::Output(text) if text.contains("pod-b")));
    stop_a.send(())?;
    loop {
        if let Update::End(status, _) = next(&a)? {
            assert_eq!(status.as_str(), "Stopped");
            break;
        }
    }
    worker_a.join().expect("first worker")?;
    assert!(matches!(next(&b)?,Update::Output(text) if text.contains("pod-b")));
    stop_b.send(())?;
    loop {
        if let Update::End(status, _) = next(&b)? {
            assert_eq!(status.as_str(), "Stopped");
            break;
        }
    }
    worker_b.join().expect("second worker")?;
    Ok(())
}
