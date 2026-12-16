use super::*;

#[test]
fn a_list_survives_the_settings_table() {
    let versions = [PhpVersion::Php74, PhpVersion::Php84];
    assert_eq!(join(&versions), "7.4,8.4");
    assert_eq!(split("7.4,8.4"), versions);
    assert_eq!(join(&[]), "none");
    assert!(split("none").is_empty());
}

#[test]
fn unknown_branches_are_left_out_and_the_order_is_fixed() {
    assert_eq!(
        split("8.4,5.6,junk,7.4"),
        [PhpVersion::Php74, PhpVersion::Php84]
    );
}
