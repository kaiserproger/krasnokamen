use super::*;
use mc_protocol::packets::ResourcePackStatus;

async fn exchange(
    required: bool,
    action: ResourcePackAction,
    wrong_id: Option<ResourcePackAction>,
) -> Option<bool> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stream = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (other, _) = listener.accept().await.unwrap();
    let mut client = Connection::new(stream);
    let mut server = Connection::new(other);
    let task = tokio::spawn(async move {
        let pack = ResourcePackSection {
            url: "https://example.org/pack.zip".into(),
            required,
            prompt: "{\"text\":\"Install pack\"}".into(),
            ..Default::default()
        };
        negotiate(&mut server, &pack, &mut ClientPrefs::default()).await
    });
    let frame = client
        .read_frame_in(mc_protocol::State::Configuration)
        .await
        .unwrap();
    assert_eq!(frame.id, ResourcePackPush::ID);
    let push = ResourcePackPush::decode(&mut frame.body.clone()).unwrap();
    assert_eq!(push.required, required);
    assert!(push.prompt.is_some());
    for action in [
        ResourcePackAction::Accepted,
        ResourcePackAction::Downloaded,
        action,
    ] {
        let id = if wrong_id == Some(action) {
            uuid::Uuid::nil()
        } else {
            push.id
        };
        client
            .send_packet(&ServerboundResourcePack {
                status: ResourcePackStatus { id, action },
            })
            .await
            .unwrap();
        if wrong_id == Some(action) {
            break;
        }
    }
    let result = tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    if result.is_err() {
        let frame = client
            .read_frame_in(mc_protocol::State::Configuration)
            .await
            .unwrap();
        assert_eq!(frame.id, ConfigurationDisconnect::ID);
    }
    result.ok()
}

#[tokio::test]
async fn serverops_pack_accept_decline_failure_and_identity() {
    use ResourcePackAction::*;
    for required in [false, true] {
        assert_eq!(
            exchange(required, SuccessfullyLoaded, None).await,
            Some(true)
        );
        for action in [
            Declined,
            FailedDownload,
            InvalidUrl,
            FailedReload,
            Discarded,
        ] {
            assert_eq!(
                exchange(required, action, None).await,
                (!required).then_some(false)
            );
        }
        for wrong in [Accepted, Downloaded, SuccessfullyLoaded] {
            assert_eq!(
                exchange(required, SuccessfullyLoaded, Some(wrong)).await,
                None
            );
        }
    }
}

async fn required_pack_session() -> (
    Connection,
    tokio::task::JoinHandle<anyhow::Result<bool>>,
    uuid::Uuid,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stream = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (other, _) = listener.accept().await.unwrap();
    let mut client = Connection::new(stream);
    let mut server = Connection::new(other);
    let task = tokio::spawn(async move {
        let pack = ResourcePackSection {
            url: "https://example.org/pack.zip".into(),
            required: true,
            ..Default::default()
        };
        negotiate(&mut server, &pack, &mut ClientPrefs::default()).await
    });
    let mut frame = client
        .read_frame_in_untimed(mc_protocol::State::Configuration)
        .await
        .unwrap();
    assert_eq!(frame.id, ResourcePackPush::ID);
    let id = ResourcePackPush::decode(&mut frame.body).unwrap().id;
    (client, task, id)
}

#[tokio::test]
async fn required_pack_accepts_status_after_ordinary_read_timeout() {
    let (mut client, task, id) = required_pack_session().await;
    // The delayed peer is the behavior under test. Real time avoids Tokio's
    // paused-clock auto-advance racing loopback I/O to the outer 120 s deadline.
    tokio::time::sleep(std::time::Duration::from_secs(11)).await;
    assert!(
        !task.is_finished(),
        "required pack used the 10 s read timeout"
    );
    client
        .send_packet(&ServerboundResourcePack {
            status: ResourcePackStatus {
                id,
                action: ResourcePackAction::SuccessfullyLoaded,
            },
        })
        .await
        .unwrap();
    let result = task.await.unwrap();
    assert!(
        matches!(result, Ok(true)),
        "delayed required-pack status: {result:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn required_pack_deadline_is_absolute() {
    let (mut client, task, id) = required_pack_session().await;
    let start = tokio::time::Instant::now();
    tokio::time::advance(std::time::Duration::from_secs(119)).await;
    assert!(!task.is_finished());
    client
        .send_packet(&ServerboundResourcePack {
            status: ResourcePackStatus {
                id,
                action: ResourcePackAction::Accepted,
            },
        })
        .await
        .unwrap();
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    let error = task.await.unwrap().unwrap_err();
    assert_eq!(
        tokio::time::Instant::now() - start,
        std::time::Duration::from_secs(120)
    );
    assert!(
        error
            .to_string()
            .contains("resource pack negotiation timed out")
    );
    let frame = client
        .read_frame_in_untimed(mc_protocol::State::Configuration)
        .await
        .unwrap();
    assert_eq!(frame.id, ConfigurationDisconnect::ID);
}

#[tokio::test(start_paused = true)]
async fn ordinary_handshake_still_times_out() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _client = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    let mut server = Connection::new(stream);
    let start = tokio::time::Instant::now();
    let task =
        tokio::spawn(async move { server.read_frame_in(mc_protocol::State::Handshake).await });
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(9)).await;
    assert!(!task.is_finished());
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    let error = task.await.unwrap().unwrap_err();
    assert_eq!(
        tokio::time::Instant::now() - start,
        std::time::Duration::from_secs(10)
    );
    assert!(error.to_string().contains("read timed out in Handshake"));
}

#[test]
fn serverops_pack_wire_matches_local_oracle_layout() {
    let packet = ResourcePackPush {
        id: uuid::Uuid::nil(),
        url: "u".into(),
        sha1: "h".into(),
        required: true,
        prompt: None,
    };
    let mut encoded = Vec::new();
    packet.encode(&mut encoded).unwrap();
    assert_eq!(ResourcePackPush::ID, 9);
    assert_eq!(&encoded[..16], &[0; 16]);
    assert_eq!(&encoded[16..], &[1, b'u', 1, b'h', 1, 0]);
    assert_eq!(
        ResourcePackPush::decode(&mut bytes::Bytes::from(encoded)).unwrap(),
        packet
    );
}

#[test]
fn item_models_require_a_pinned_zip_and_exact_custom_identifiers() {
    use crate::config::EdgeConfig;

    let url = "url = 'https://example.org/pack.zip'";
    let hash = "sha1 = '0123456789abcdef0123456789abcdef01234567'";
    for (url, hash, model) in [
        ("", hash, "carriages:wagon"),
        (url, "", "carriages:wagon"),
        (url, hash, "wagon"),
        (url, hash, "carriages:*"),
        (url, hash, "carriages:Wagon"),
        (url, hash, "carriages:"),
    ] {
        let text = format!("[resource_pack]\n{url}\n{hash}\nitem_models=['{model}']");
        assert!(EdgeConfig::from_toml(&text, None).is_err(), "{text}");
    }
}

#[test]
fn only_an_installed_carriages_package_requires_all_three_models_at_startup() {
    use crate::config::EdgeConfig;
    use mc_script::PluginPackage;

    let installed = [PluginPackage::new("carriages", "plugins/other", vec![])];
    let unrelated = [PluginPackage::new("other", "plugins/carriages", vec![])];
    let absent = ResourcePackSection::default();
    validate_for_plugins(&absent, &[]).unwrap();
    validate_for_plugins(&absent, &unrelated).unwrap();
    assert!(validate_for_plugins(&absent, &installed).is_err());
    let mut pack = EdgeConfig::from_toml(
        r#"[resource_pack]
           url = "https://example.org/pack.zip"
           sha1 = "0123456789abcdef0123456789abcdef01234567"
           item_models = ["carriages:harness", "carriages:wagon", "carriages:wagon_body"]"#,
        None,
    )
    .unwrap()
    .resource_pack;
    validate_for_plugins(&pack, &unrelated).unwrap();
    let err = validate_for_plugins(&pack, &installed).unwrap_err();
    assert!(err.to_string().contains("resource_pack.required"));
    pack.required = true;
    validate_for_plugins(&pack, &installed).unwrap();
    for name in [
        "carriages:harness",
        "carriages:wagon",
        "carriages:wagon_body",
    ] {
        let mut incomplete = pack.clone();
        std::sync::Arc::make_mut(&mut incomplete.item_models).remove(name);
        let error = validate_for_plugins(&incomplete, &installed).unwrap_err();
        assert!(error.to_string().contains(name));
    }
    pack.sha1.clear();
    assert!(validate_for_plugins(&pack, &installed).is_err());
}

#[test]
fn serverops_pack_config_rejects_bad_urls_hashes_and_prompts() {
    let mut pack = ResourcePackSection {
        url: "file:///private.zip".into(),
        ..Default::default()
    };
    assert!(validate(&pack).is_err());
    pack.url = "https://example.org/pack.zip".into();
    pack.sha1 = "not-a-hash".into();
    assert!(validate(&pack).is_err());
    pack.sha1 = "a".repeat(40);
    pack.prompt = "not json".into();
    assert!(validate(&pack).is_err());
    pack.prompt = "{\"text\":\"Install\",\"bold\":true,\"extra\":[\" now\"]}".into();
    assert!(validate(&pack).is_ok());
}
