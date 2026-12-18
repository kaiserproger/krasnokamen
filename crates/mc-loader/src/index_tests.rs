use std::io::Write;

use super::*;

fn verified(index: &str) -> Result<LoaderArtifactIndex, LoaderHandshakeError> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file(
            LOADER_ARTIFACT_INDEX_PATH,
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    archive.write_all(index.as_bytes()).unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    read_index_from_artifact_bytes(
        &bytes,
        Path::new("fixture.bundle"),
        bytes.len() as u64,
        &sha256,
    )
}

fn declared(index: &str) -> Result<Vec<mc_script::ScriptClientViewKey>, LoaderHandshakeError> {
    declared_screen_keys(&verified(index)?, "example")
}

#[test]
fn carrier_conduction_requires_an_owned_block_and_a_boolean_opt_in() {
    let block = |extra: &str| {
        let index = verified(&format!(
            r#"{{"schema":2,"blocks":[{{"id":"industry:cable","name":"Cable","model":"industry:block/cable","carrier":"minecraft:blue_glazed_terracotta","drop_item":"industry:cable"{extra}}}]}}"#
        ))?;
        verify_declared_block(&index, "industry")
    };
    for extra in ["", r#","redstone_conductor":false"#] {
        assert!(!block(extra).unwrap().redstone_conductor);
    }
    assert!(
        block(r#","redstone_conductor":true"#)
            .unwrap()
            .redstone_conductor
    );
    for extra in [
        r#","redstone_conductor":"true""#,
        r#","redstone_conductor":null"#,
        r#","redstone_conductor":1"#,
        r#","redstone_conductor":false,"redstone_conductor":true"#,
        r#","conductor":true"#,
    ] {
        assert!(matches!(
            block(extra),
            Err(LoaderHandshakeError::ArtifactIndex(_))
        ));
    }
}

#[test]
fn arbitrary_declared_screen_ids_are_request_keys() {
    assert_eq!(
        declared(
            r#"{"schema":2,"screens":[
                {"id":"example:panel/main"},
                {"id":"example:overlay","overlay":true}
            ]}"#,
        )
        .unwrap(),
        vec![
            mc_script::ScriptClientViewKey::try_new("example:panel/main").unwrap(),
            mc_script::ScriptClientViewKey::try_new("example:overlay").unwrap(),
        ]
    );
}

#[test]
fn invalid_screen_declarations_still_fail_before_routing() {
    for index in [
        r#"{"schema":2,"screens":[]}"#,
        r#"{"schema":2,"screens":[{"id":"panel"}]}"#,
        r#"{"schema":2,"screens":[{"id":"example:Panel"}]}"#,
        r#"{"schema":2,"screens":[{"id":"other:panel"}]}"#,
        r#"{"schema":2,"screens":[{"id":"example:"}]}"#,
    ] {
        assert!(matches!(
            declared(index),
            Err(LoaderHandshakeError::ArtifactIndex(_))
        ));
    }
}
