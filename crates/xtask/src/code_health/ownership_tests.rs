use std::path::Path;

use super::scan_domain_type_ownership;

#[test]
fn protocol_domain_owners_are_checked_by_exact_identifier() {
    let path = Path::new("/workspace/crates/mc-protocol/src/packets/play.rs");
    let source = r#"
        pub(crate) struct
            ItemStack;
        mod nested { enum Direction { North } }
        pub struct ItemStackCache;
        #[cfg(test)] struct GameMode;
        #[cfg(test)] mod tests { struct InteractionHand; }
    "#;
    let mut findings = Vec::new();
    scan_domain_type_ownership(path, source, &mut findings);
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings[0].message.contains("`ItemStack`"));
    assert_eq!(findings[0].line, 3);
    assert!(findings[1].message.contains("`Direction`"));
}

#[test]
fn ownership_scan_fails_closed_on_invalid_target_source() {
    let mut findings = Vec::new();
    scan_domain_type_ownership(
        Path::new("/workspace/crates/mc-protocol/src/packets/play.rs"),
        "pub struct {",
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert!(
        findings[0]
            .message
            .contains("cannot inspect protocol domain ownership")
    );
}
