use super::*;

#[test]
fn ssh_and_ec2_icons_are_distinct_and_embedded() {
    let ssh = ssh_icon_path(false);
    let ec2 = ssh_icon_path(true);
    assert_ne!(ssh, ec2);
    for path in [ssh, ec2] {
        let svg = Assets.load(path).unwrap().expect(path);
        assert!(std::str::from_utf8(&svg).unwrap().contains("<svg"));
    }
}
