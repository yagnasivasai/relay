use super::{name_matches_filter, permission_label};

#[test]
fn filename_filter_preserves_ascii_and_unicode_lowercasing() {
    let mut folded = String::new();
    assert!(name_matches_filter("BUILD.LOG", "build", &mut folded));
    assert!(!name_matches_filter("B", "build", &mut folded));
    assert!(name_matches_filter("Résumé.TXT", "résumé", &mut folded));
    assert!(name_matches_filter("ΟΣ", "ος", &mut folded));
    assert!(!name_matches_filter("notes.txt", "résumé", &mut folded));
}

#[test]
fn permission_labels_preserve_special_bits_and_ignore_file_type() {
    assert_eq!(permission_label(0o100644), "rw-r--r--");
    assert_eq!(permission_label(0o040755), "rwxr-xr-x");
    assert_eq!(permission_label(0o104755), "rwsr-xr-x");
    assert_eq!(permission_label(0o102640), "rw-r-S---");
    assert_eq!(permission_label(0o041777), "rwxrwxrwt");
}
