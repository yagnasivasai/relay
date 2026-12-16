use super::{Preset, RunPlan, custom_plan};

#[test]
fn custom_command_keeps_target_and_scope_under_relay_control() {
    let RunPlan::Custom { args, scope } =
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
