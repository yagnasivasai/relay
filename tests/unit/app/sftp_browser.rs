use super::permission_label;

#[test]
fn permission_labels_preserve_special_bits_and_ignore_file_type() {
    assert_eq!(permission_label(0o100644), "rw-r--r--");
    assert_eq!(permission_label(0o040755), "rwxr-xr-x");
    assert_eq!(permission_label(0o104755), "rwsr-xr-x");
    assert_eq!(permission_label(0o102640), "rw-r-S---");
    assert_eq!(permission_label(0o041777), "rwxrwxrwt");
}
