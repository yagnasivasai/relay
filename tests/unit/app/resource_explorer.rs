use super::{Action, Resource};
use crate::kubernetes::RunPlan;

fn args(plan: RunPlan) -> Vec<String> {
    let RunPlan::Custom { args, .. } = plan else {
        panic!("Expected a read-only custom plan")
    };
    args
}

#[test]
fn explorer_builds_scoped_read_only_actions() {
    assert_eq!(
        args(Resource::Pods.plan("", "", Action::List).unwrap()),
        ["get", "pods", "--all-namespaces"]
    );
    assert_eq!(
        args(Resource::Nodes.plan("dev", "", Action::List).unwrap()),
        ["get", "nodes"]
    );
    assert_eq!(
        args(Resource::Services.plan("dev", "api", Action::Yaml).unwrap()),
        ["get", "services", "api", "--namespace=dev", "--output=yaml"]
    );
    assert_eq!(
        args(
            Resource::Pods
                .plan("dev", "api-123", Action::Describe)
                .unwrap()
        ),
        ["describe", "pods", "api-123", "--namespace=dev"]
    );
    assert!(
        Resource::Pods
            .plan("dev", "--all-namespaces", Action::Yaml)
            .is_err()
    );
    assert!(Resource::Pods.plan("dev -A", "", Action::List).is_err());
}
