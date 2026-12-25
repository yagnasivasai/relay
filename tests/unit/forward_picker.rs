use super::parse_names;

#[test]
fn discovery_returns_sorted_unique_resource_names() {
    let response = br#"{"items":[
        {"metadata":{"name":"service-b"}},
        {"metadata":{"name":"service-a"}},
        {"metadata":{"name":"service-a"}},
        {"metadata":{"name":"--invalid"}},
        {"metadata":{}}
    ]}"#;
    assert_eq!(parse_names(response).unwrap(), ["service-a", "service-b"]);
    assert!(parse_names(br#"{"kind":"Status"}"#).is_err());
}
