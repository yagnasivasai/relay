use super::{Interval, KubernetesView};

#[test]
fn legacy_view_settings_keep_auto_refresh_opt_in() {
    let old: KubernetesView =
        serde_json::from_str(r#"{"layout":"grid","resize_columns":false}"#).unwrap();
    assert!(!old.auto_refresh);
    assert!(!old.resize_columns);
    assert_eq!(old.refresh_interval.seconds(), 30);
    let selected = KubernetesView {
        auto_refresh: true,
        refresh_interval: Interval::Ten,
        ..old
    };
    let restored: KubernetesView =
        serde_json::from_slice(&serde_json::to_vec(&selected).unwrap()).unwrap();
    assert!(restored.auto_refresh);
    assert_eq!(restored.refresh_interval.seconds(), 10);
}
