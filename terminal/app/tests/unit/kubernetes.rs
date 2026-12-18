use super::{
    CheckResult, CustomPreset, Preset, RunPlan, Status, command_suggestion, custom_plan,
    join_kubeconfigs, pod_rows,
};

#[test]
fn suggests_clear_command_typos_without_rewriting_custom_resources() {
    for (typed, expected) in [
        ("get podss", "get pods"),
        ("get pdos", "get pods"),
        (
            "kubectl get podss/web -n staging -o wide",
            "kubectl get pods/web -n staging -o wide",
        ),
        ("gte pods -A", "get pods -A"),
    ] {
        assert_eq!(command_suggestion(typed).as_deref(), Some(expected));
    }
    for typed in [
        "get pods",
        "get pod",
        "get po",
        "get widgets.example.com",
        "get podss -o unknown",
        "get podss/",
        "delete pods",
    ] {
        assert_eq!(command_suggestion(typed), None, "{typed}");
    }
}

#[test]
fn saved_custom_preset_keeps_its_name_and_revalidates_its_command() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("presets.json");
    let preset = CustomPreset {
        name: "Staging pods".into(),
        command: "kubectl get pods -n staging".into(),
    };
    crate::write_json(&path, &[preset]).unwrap();
    let mut saved: Vec<CustomPreset> = crate::read_json(&path).unwrap();

    let plan = saved[0].plan().unwrap();
    assert_eq!(plan.label(), "Staging pods");
    assert_eq!(plan.scope(), "Namespace staging");
    let RunPlan::Custom { args, .. } = plan else {
        panic!("expected a custom preset plan");
    };
    assert_eq!(args, ["get", "pods", "--namespace=staging"]);

    saved[0].command = "kubectl get pods --context=production".into();
    assert!(saved[0].plan().is_err());
}

#[test]
fn pod_table_uses_container_readiness_and_waiting_reason() {
    let response: serde_json::Value = serde_json::from_str(
        r#"{"items":[
        {
            "metadata":{"namespace":"payments","name":"ledger"},
            "spec":{"containers":[{"name":"ledger"},{"name":"proxy"}]},
            "status":{"phase":"Running","containerStatuses":[
                {"ready":false,"restartCount":14,"state":{"waiting":{"reason":"CrashLoopBackOff"}}},
                {"ready":true,"restartCount":1}
            ]}
        },
        {"metadata":{"name":"finished"},"status":{"phase":"Succeeded"}}
    ]}"#,
    )
    .unwrap();
    let rows = pod_rows(response["items"].as_array().unwrap());
    assert_eq!(rows[0].namespace, "payments");
    assert_eq!(rows[0].name, "ledger");
    assert_eq!(rows[0].ready, "1/2");
    assert_eq!(rows[0].restarts, 15);
    assert_eq!(rows[0].status, "CrashLoopBackOff");
    assert!(rows[0].state == Status::Failed);
    assert!(rows[1].state == Status::Ok);
}

#[test]
fn custom_command_keeps_target_and_scope_under_relay_control() {
    let RunPlan::Custom { args, scope, .. } =
        custom_plan("kubectl get deployments.apps/web -n staging -o wide").unwrap()
    else {
        panic!("expected a custom run plan");
    };
    assert_eq!(
        args,
        [
            "get",
            "deployments.apps/web",
            "--namespace=staging",
            "--output=wide"
        ]
    );
    assert_eq!(scope, "Namespace staging");
    for command in [
        "delete pods",
        "get pods --context=production",
        "get --raw=/api",
        "get pods --server=https://example.com",
        "get pods -f manifest.yaml",
        "get pods -o go-template-file",
        "get pods -A -n staging",
        "get pods; kubectl delete pods",
    ] {
        assert!(custom_plan(command).is_err(), "{command}");
    }
}

#[test]
fn health_reports_unready_resources_and_skips_completed_pods() {
    let (summary, issues) = Preset::Pods
        .summarize(
            r#"{"items":[
                {"status":{"phase":"Succeeded"}},
                {"status":{"phase":"Pending"}},
                {"status":{"phase":"Failed","conditions":[{"type":"Ready","status":"True"}]}},
                {"status":{"phase":"Running","conditions":[{"type":"Ready","status":"True"}]}}
            ]}"#,
        )
        .unwrap();
    assert_eq!(summary, "2/4 pods need attention");
    assert!(issues);

    let (summary, issues) = Preset::Deployments
        .summarize(
            r#"{"items":[
                {"spec":{"replicas":0},"status":{}},
                {"spec":{"replicas":3},"status":{"availableReplicas":2}}
            ]}"#,
        )
        .unwrap();
    assert_eq!(summary, "1/2 deployments below desired availability");
    assert!(issues);
    assert!(Preset::Nodes.summarize(r#"{"status":"Failure"}"#).is_err());
}

#[test]
fn new_presets_count_only_real_problems() {
    let pods = r#"{"items":[
        {"status":{"containerStatuses":[{"restartCount":9,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]}},
        {"status":{"initContainerStatuses":[{"restartCount":0,"state":{"waiting":{"reason":"ErrImagePull"}}}],"containerStatuses":[]}},
        {"status":{"containerStatuses":[{"restartCount":4,"state":{"running":{}}}]}},
        {"status":{"containerStatuses":[{"restartCount":5,"state":{"running":{}}}]}},
        {"status":{"containerStatuses":[{"restartCount":0,"state":{"waiting":{"reason":"ContainerCreating"}}}]}},
        {"status":{}}
    ]}"#;
    let (summary, issues) = Preset::PodErrors.summarize(pods).unwrap();
    assert_eq!(summary, "2/6 pods have container start errors");
    assert!(issues);
    let (summary, issues) = Preset::Restarts.summarize(pods).unwrap();
    assert_eq!(summary, "2/6 pods have a container restarted 5+ times");
    assert!(issues);

    let (summary, issues) = Preset::Volumes
        .summarize(r#"{"items":[{"status":{"phase":"Bound"}},{"status":{"phase":"Pending"}},{"status":{}}]}"#)
        .unwrap();
    assert_eq!(summary, "2/3 volume claims not bound");
    assert!(issues);

    let (summary, issues) = Preset::Jobs
        .summarize(
            r#"{"items":[
            {"status":{"conditions":[{"type":"Failed","status":"True"}]}},
            {"status":{"conditions":[{"type":"Complete","status":"True"}]}},
            {"status":{"conditions":[{"type":"Failed","status":"False"}]}},
            {"status":{}}
        ]}"#,
        )
        .unwrap();
    assert_eq!(summary, "1/4 jobs failed");
    assert!(issues);

    let (summary, issues) = Preset::Volumes.summarize(r#"{"items":[]}"#).unwrap();
    assert_eq!(summary, "0/0 volume claims not bound");
    assert!(!issues);
}

#[test]
fn version_reports_the_server_and_rejects_client_only_output() {
    let (summary, issues) = Preset::Version
        .summarize(r#"{"clientVersion":{"gitVersion":"v1.30.0"},"serverVersion":{"gitVersion":"v1.29.4"}}"#)
        .unwrap();
    assert_eq!(summary, "Server v1.29.4");
    assert!(!issues);
    assert!(
        Preset::Version
            .summarize(r#"{"clientVersion":{"gitVersion":"v1.30.0"}}"#)
            .is_err()
    );
}

#[test]
fn quick_health_stays_a_subset_of_the_presets_menu() {
    assert_eq!(Preset::QUICK.len(), 5);
    for preset in Preset::QUICK {
        assert!(
            Preset::ALL
                .iter()
                .any(|candidate| candidate.label() == preset.label())
        );
    }
    let mut labels: Vec<_> = Preset::ALL.iter().map(|preset| preset.label()).collect();
    labels.sort_unstable();
    labels.dedup();
    assert_eq!(labels.len(), Preset::ALL.len());
}

fn check(label: &'static str, summary: &str, failed: bool, issues: bool) -> CheckResult {
    CheckResult {
        index: 0,
        label,
        command: String::new(),
        summary: summary.into(),
        output: Default::default(),
        failed,
        issues,
        pods: None,
    }
}

#[test]
fn status_reports_the_worst_check() {
    let mixed = [
        check("a", "fine", false, false),
        check("b", "odd", false, true),
    ];
    assert!(Status::of(Some(&mixed[..])) == Status::Attention);
    let broken = [
        check("a", "fine", false, true),
        check("b", "down", true, false),
    ];
    assert!(Status::of(Some(&broken[..])) == Status::Failed);
    assert!(Status::of(Some(&[])) == Status::Ok);
    assert!(Status::of(None) == Status::Pending);
}

#[test]
fn kubeconfig_list_joins_with_the_platform_separator() {
    assert_eq!(join_kubeconfigs(&[]).unwrap(), None);
    let (a, b) = (
        std::env::temp_dir()
            .join("one")
            .to_string_lossy()
            .into_owned(),
        std::env::temp_dir()
            .join("two")
            .to_string_lossy()
            .into_owned(),
    );
    let joined = join_kubeconfigs(&[a.clone(), b.clone()]).unwrap().unwrap();
    let split: Vec<_> = std::env::split_paths(&joined).collect();
    assert_eq!(
        split,
        [std::path::PathBuf::from(a), std::path::PathBuf::from(b)]
    );
    let unusable = if cfg!(windows) {
        "bad\"path"
    } else {
        "bad:path"
    };
    assert!(join_kubeconfigs(&[unusable.to_owned()]).is_err());
}

#[test]
fn top_is_allowed_for_nodes_and_pods_only() {
    let RunPlan::Custom { args, scope, .. } = custom_plan("kubectl top nodes").unwrap() else {
        panic!("expected a custom run plan");
    };
    assert_eq!(args, ["top", "nodes"]);
    assert_eq!(scope, "Cluster-wide");
    let RunPlan::Custom { args, scope, .. } = custom_plan("top pods -n staging").unwrap() else {
        panic!("expected a custom run plan");
    };
    assert_eq!(args, ["top", "pods", "--namespace=staging"]);
    assert_eq!(scope, "Namespace staging");
    assert!(custom_plan("top pods -A").is_ok());
    for command in [
        "top nodes -A",
        "top nodes -n kube-system",
        "top deployments",
        "top pod/web",
        "top pods -o yaml",
        "top",
    ] {
        assert!(custom_plan(command).is_err(), "{command}");
    }
}

#[test]
fn node_usage_flags_busy_and_unmeasured_nodes() {
    let (summary, issues) = Preset::NodeUsage
        .summarize("n1   250m   12%   1024Mi   40%\nn2   900m   71%   2048Mi   64%\n")
        .unwrap();
    assert_eq!(
        summary,
        "2 nodes · highest CPU 71% (n2) · highest memory 64% (n2)"
    );
    assert!(!issues);
    let (summary, issues) = Preset::NodeUsage
        .summarize("n1   1900m   95%   1024Mi   40%\n")
        .unwrap();
    assert!(summary.contains("highest CPU 95% (n1)"));
    assert!(issues);
    let (summary, issues) = Preset::NodeUsage
        .summarize("n1   <unknown>   <unknown>   <unknown>   <unknown>\n")
        .unwrap();
    assert_eq!(summary, "1 nodes · 1 without metrics");
    assert!(issues);
    assert!(Preset::NodeUsage.summarize("").is_err());
    assert!(Preset::NodeUsage.summarize("garbage line").is_err());
}
#[test]
fn keeps_command_output_past_the_old_display_limit() {
    let stdout = format!("{}\nlast output line\n", "x".repeat(9_000));
    let stderr = format!("{}\nlast diagnostic\n", "y".repeat(9_000));
    assert_eq!(super::command_output(&stdout, &stderr), stdout + &stderr);
}
