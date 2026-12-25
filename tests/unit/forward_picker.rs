use super::parse_resources;

#[test]
fn discovery_returns_sorted_unique_resource_names() {
    let response = br#"{"items":[
        {"metadata":{"name":"service-b"}},
        {"metadata":{"name":"service-a"}},
        {"metadata":{"name":"service-a"}},
        {"metadata":{"name":"--invalid"}},
        {"metadata":{}}
    ]}"#;
    let resources = parse_resources(response).unwrap();
    assert!(
        resources
            .iter()
            .map(|resource| resource.name.as_str())
            .eq(["service-a", "service-b"])
    );
    assert!(parse_resources(br#"{"kind":"Status"}"#).is_err());
}

#[test]
fn service_ports_use_tcp_service_ports_in_declared_order() {
    let response = br#"{"items":[{"metadata":{"name":"api"},"spec":{"ports":[
        {"port":443,"targetPort":"https","protocol":"TCP"},
        {"port":80,"targetPort":8080},
        {"port":53,"protocol":"UDP"},
        {"port":5000,"protocol":"SCTP"},
        {"port":443},
        {"port":0},
        {"port":65536}
    ]}}]}"#;
    assert_eq!(parse_resources(response).unwrap()[0].ports, [443, 80]);
}
