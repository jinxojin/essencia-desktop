//! Unit tests for `peer_sync.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::*;
use crate::integrations::peer_sync::MemorySyncSecretStore;
use crate::services::core::domain::{CaptureKind, CollectionKind, TaskStatus};
use crate::services::store::StoreOpenMode;
use crate::services::{CaptureRecord, DEFAULT_AI_STATUS};
use crate::test_support::unique_temp_dir;
use std::sync::Arc;

fn test_identity(
    device_hex: &str,
    vault: &crate::services::core::crypto::VaultKey,
) -> SyncIdentity {
    SyncIdentity::with_material(DeviceId::parse(device_hex).unwrap(), vault.clone())
}

async fn open_store(identity: SyncIdentity) -> Arc<SpaceStore> {
    Arc::new(
        SpaceStore::open_with(
            StoreOpenMode::InMemory,
            Arc::new(MemorySyncSecretStore::with_identity(identity)),
        )
        .await
        .unwrap(),
    )
}

fn sample_capture(id: &EntityId, title: &str, body: &str) -> Capture {
    Capture {
        id: id.clone(),
        source_id: LOCAL_SOURCE_ID.to_owned(),
        kind: CaptureKind::Note,
        title: title.to_owned(),
        summary: String::new(),
        body: body.to_owned(),
        created_at: Some("2026-12-01T09:00:00".to_owned()),
        audio_path: None,
        audio_duration: None,
        transcript: None,
        image_caption: None,
        image_asset: None,
        ai_status: "idle".to_owned(),
        ai_discarded_image: false,
        tags: Vec::new(),
        ai_stamp: AiStamp::legacy(),
        links: Vec::new(),
        audio_asset: None,
        collection_ids: Vec::new(),
        trashed_at: None,
        stamp: SyncStamp::legacy(),
    }
}

struct Peer {
    store: Arc<SpaceStore>,
    service: PeerSyncService,
    device: String,
}

async fn open_store_with_blobs(
    identity: SyncIdentity,
    blob_root: std::path::PathBuf,
) -> Arc<SpaceStore> {
    Arc::new(
        SpaceStore::open_with_blobs(
            StoreOpenMode::InMemory,
            Arc::new(MemorySyncSecretStore::with_identity(identity)),
            Arc::new(crate::services::blobs::BlobStore::new(blob_root)),
        )
        .await
        .unwrap(),
    )
}

async fn pair_of_with_blob_roots(
    vault: &crate::services::core::crypto::VaultKey,
    a_root: std::path::PathBuf,
    b_root: std::path::PathBuf,
) -> (Peer, Peer) {
    let a = open_store_with_blobs(test_identity("a1a2a3a4a5a6a7a8", vault), a_root).await;
    let b = open_store_with_blobs(test_identity("b1b2b3b4b5b6b7b8", vault), b_root).await;
    let pair_a = Peer {
        device: a.sync_identity().device_id().as_str().to_owned(),
        service: PeerSyncService::new(Arc::clone(&a)),
        store: a,
    };
    let pair_b = Peer {
        device: b.sync_identity().device_id().as_str().to_owned(),
        service: PeerSyncService::new(Arc::clone(&b)),
        store: b,
    };
    (pair_a, pair_b)
}

async fn pair_of(vault: &crate::services::core::crypto::VaultKey) -> (Peer, Peer) {
    let a = open_store(test_identity("a1a2a3a4a5a6a7a8", vault)).await;
    let b = open_store(test_identity("b1b2b3b4b5b6b7b8", vault)).await;
    let pair_a = Peer {
        device: a.sync_identity().device_id().as_str().to_owned(),
        service: PeerSyncService::new(Arc::clone(&a)),
        store: a,
    };
    let pair_b = Peer {
        device: b.sync_identity().device_id().as_str().to_owned(),
        service: PeerSyncService::new(Arc::clone(&b)),
        store: b,
    };
    (pair_a, pair_b)
}

async fn export_all(peer: &Peer, other_device: &str) -> Vec<SyncEvent> {
    peer.service
        .export_batch(0, Some(other_device), 1024)
        .await
        .unwrap()
}

async fn title_of(store: &SpaceStore, capture_id: &str) -> Option<String> {
    store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id)
        .await
        .unwrap()
        .map(|row| row.title)
}

async fn stamp_of(store: &SpaceStore, kind: &str, entity_id: &str) -> Option<EntityStamp> {
    store
        .database()
        .get_entity_stamp(kind, LOCAL_SOURCE_ID, entity_id)
        .await
        .unwrap()
}

#[tokio::test]
async fn dual_stamp_converges_in_both_delivery_orders() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();

    // Order 1: user edit lands before AI enrichment.
    let (a1, b1) = pair_of(&vault).await;
    let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body v1"))
        .unwrap();
    a1.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b1.service.apply_peer_batch(&[seed]).await.unwrap();
    a1.store
        .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "user edit")
        .await
        .unwrap();
    a1.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "AI summary",
            Some("AI transcript"),
            None,
            "done",
            false,
        )
        .await
        .unwrap();
    let a_events = export_all(&a1, &b1.device).await;
    let b_events = export_all(&b1, &a1.device).await;
    let mut got = b1.service.apply_peer_batch(&a_events).await.unwrap();
    assert_eq!(got.applied, 2, "user edit + ai enrich both merge");
    got = a1.service.apply_peer_batch(&b_events).await.unwrap();
    assert_eq!(got.applied, 0);
    for peer in [&a1, &b1] {
        let row = peer
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.body, "user edit", "user group wins on both");
        assert_eq!(row.summary, "AI summary", "AI group survives on both");
        assert_eq!(row.transcript.as_deref(), Some("AI transcript"));
        assert_eq!(row.ai_status, "done");
    }

    // Order 2: AI enrichment lands before the user edit.
    let capture_id = EntityId::new();
    let (a2, b2) = pair_of(&vault).await;
    let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body v1"))
        .unwrap();
    a2.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b2.service.apply_peer_batch(&[seed]).await.unwrap();
    a2.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "AI summary",
            None,
            Some("AI caption"),
            "done",
            true,
        )
        .await
        .unwrap();
    a2.store
        .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "user edit")
        .await
        .unwrap();
    let a_events = export_all(&a2, &b2.device).await;
    let b_events = export_all(&b2, &a2.device).await;
    // AI-first delivery order: hand B the enrichment event, then the
    // later user-edit event (the reverse of this pair's creation order).
    let mine: Vec<SyncEvent> = a_events
        .iter()
        .filter(|e| {
            e.device_id.as_str() == a2.device
                || e.ai_device
                    .as_ref()
                    .is_some_and(|d| d.as_str() == a2.device)
        })
        .cloned()
        .collect();
    assert_eq!(mine.len(), 2);
    // Export order is `seq` order = creation order: enrichment first.
    assert!(mine[0].ai_hlc.is_some());
    assert!(mine[1].hlc > mine[0].hlc);
    let ai_events = vec![mine[0].clone()];
    let user_events = vec![mine[1].clone()];
    let out_ai = b2.service.apply_peer_batch(&ai_events).await.unwrap();
    let out_edit = b2.service.apply_peer_batch(&user_events).await.unwrap();
    assert_eq!(out_ai.applied, 1);
    assert_eq!(out_edit.applied, 1);
    a2.service.apply_peer_batch(&b_events).await.unwrap();
    for peer in [&a2, &b2] {
        let row = peer
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.body, "user edit");
        assert_eq!(row.summary, "AI summary");
        assert_eq!(row.image_caption.as_deref(), Some("AI caption"));
        assert!(row.ai_discarded_image);
    }
}

#[tokio::test]
async fn stale_ai_enrichment_never_clobbers_newer_local_ai() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let seed =
        SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body")).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b.service.apply_peer_batch(&[seed]).await.unwrap();
    // B enriches locally (newest AI stamp).
    b.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "B summary",
            None,
            None,
            "done",
            false,
        )
        .await
        .unwrap();
    // B-authored events are never paged back to B.
    let a_events = export_all(&a, &b.device).await;
    assert!(a_events.iter().all(|e| e.device_id.as_str() != b.device));
    // Keep the two enrichments in distinct wall-clock milliseconds:
    // the AI-stamp merge is a strict `>`, so stamps landing in the
    // same millisecond tie and the incoming enrichment is stale
    // (observed on the fast CI runner, 2026-12-24 run 51642826346).
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    // A enriches now too (its AI stamp is newer than B's).
    a.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "A summary",
            None,
            None,
            "done",
            false,
        )
        .await
        .unwrap();
    let a_events = export_all(&a, &b.device).await;
    let outcome = b.service.apply_peer_batch(&a_events).await.unwrap();
    assert_eq!(outcome.applied, 1);
    let row = b
        .store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.summary, "A summary", "newer AI stamp wins");
}

#[tokio::test]
async fn zero_ai_hlc_normalizes_to_legacy_and_never_outranks_local() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let capture = sample_capture(&capture_id, "Title", "body");
    // A never-enriched capture carries the reserved legacy AI stamp, and
    // mobile always populates the header from it — so `ai_hlc` arrives as
    // `Some(Hlc::ZERO)`, never `None`.
    assert_eq!(capture.ai_stamp.hlc, Hlc::ZERO);
    // Author the capture locally on A so the export carries A's own real
    // device id (the vault-only seed above signs as the reserved legacy
    // device, which would make both branches of the match identical).
    let record = CaptureRecord {
        id: capture_id.as_str().to_owned(),
        kind: crate::services::ServiceCaptureKind::Note,
        title: "Title".to_owned(),
        summary: "body".to_owned(),
        body: String::new(),
        audio_duration: None,
        image_caption: None,
        image_asset: None,
        audio_path: None,
        transcript: None,
        ai_status: DEFAULT_AI_STATUS.to_owned(),
        ai_discarded_image: false,
        tags: Vec::new(),
        links: Vec::new(),
        collection_ids: Vec::new(),
        related_ids: Vec::new(),
        created_label: String::new(),
        created_at: None,
        deleted_at: None,
    };
    a.store
        .save_capture(LOCAL_SOURCE_ID, &record)
        .await
        .expect("save capture on A");
    let a_events = export_all(&a, &b.device).await;
    assert!(!a_events.is_empty(), "A exports the never-enriched capture");
    assert_eq!(a_events[0].ai_hlc, Some(Hlc::ZERO));
    assert_eq!(a_events[0].device_id.as_str(), "a1a2a3a4a5a6a7a8");
    // B has never seen the capture, so this lands as an insert and takes
    // the incoming AI stamp verbatim.
    b.service.apply_peer_batch(&a_events).await.unwrap();
    // Before normalization this compared `AiStamp { ZERO, author }` >
    // `AiStamp { ZERO, legacy }` (the legacy device id sorts lowest), so
    // the incoming stamp "won" and the row recorded the *author* as the
    // AI origin. Normalized, it must resolve to the reserved legacy stamp.
    let stamp = stamp_of(b.store.as_ref(), "capture", capture_id.as_str())
        .await
        .expect("capture stamp");
    let legacy_device = DeviceId::legacy().as_str().to_owned();
    assert_eq!(
        stamp.ai_origin_device.as_deref(),
        Some(legacy_device.as_str()),
        "a ZERO ai_hlc must normalize to the legacy AI stamp, not the author: {stamp:?}"
    );
    let zero_hlc = Hlc::ZERO.encode();
    assert_eq!(
        stamp.ai_hlc.as_deref(),
        Some(zero_hlc.as_str()),
        "the normalized AI stamp shares the legacy epoch encoding"
    );
}

#[tokio::test]
async fn tag_deletion_propagates_and_links_keep_user_ownership() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let mut capture = sample_capture(&capture_id, "Title", "body");
    capture.tags = vec!["alpha".to_owned(), "beta".to_owned()];
    capture.links = vec![CaptureLink {
        url: "https://example.com".to_owned(),
        title: "User link".to_owned(),
        domain: "example.com".to_owned(),
    }];
    let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b.service.apply_peer_batch(&[seed]).await.unwrap();
    // A deletes the tag set (USER group), then enriches (AI group).
    a.store
        .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "body")
        .await
        .unwrap();
    // Re-seal with empty tags directly to isolate the tag-delete path.
    let vault_a = a.service.identity().vault().clone();
    let mut emptied = sample_capture(&capture_id, "Title", "body");
    emptied.links = capture.links.clone();
    let stamp = stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
        .await
        .unwrap();
    emptied.stamp = SyncStamp {
        hlc: Hlc::decode(stamp.hlc.as_deref().unwrap()).unwrap(),
        device: DeviceId::parse(stamp.origin_device.as_deref().unwrap()).unwrap(),
        deleted: false,
    };
    let delete_event = SyncEvent::capture_upsert(&vault_a, &emptied).unwrap();
    let outcome = b.service.apply_peer_batch(&[delete_event]).await.unwrap();
    assert_eq!(outcome.applied, 1);
    let row = b
        .store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert!(
        row.tags.is_empty(),
        "tag deletion converges (no union-merge)"
    );
    assert_eq!(row.links.len(), 1, "links ride the user stamp");
    assert_eq!(row.links[0].title, "User link");
}

#[tokio::test]
async fn local_audio_path_survives_peer_apply() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let mut capture = sample_capture(&capture_id, "Title", "body");
    capture.audio_path = Some("/remote/phone/voice.wav".to_owned());
    let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b.service.apply_peer_batch(&[seed]).await.unwrap();
    // B holds a local media file path on the same row.
    sqlx::query("UPDATE captures SET audio_path = ? WHERE capture_id = ?")
        .bind("/home/user/local/voice.wav")
        .bind(capture_id.as_str())
        .execute(b.store.database().pool())
        .await
        .unwrap();
    // A sends a user edit and an AI enrichment.
    a.store
        .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "edited")
        .await
        .unwrap();
    a.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "sum",
            Some("transcript"),
            None,
            "done",
            false,
        )
        .await
        .unwrap();
    let a_events = export_all(&a, &b.device).await;
    b.service.apply_peer_batch(&a_events).await.unwrap();
    let row = b
        .store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.body, "edited");
    assert_eq!(row.summary, "sum");
    assert_eq!(
        row.audio_path.as_deref(),
        Some("/home/user/local/voice.wav"),
        "audio_path is device-local and never travels"
    );
}

#[tokio::test]
async fn peer_receive_resolves_hashes_to_local_blob_paths_when_present() {
    use crate::services::core::crypto::content_hash;

    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let a_root = unique_temp_dir("present-a");
    let b_root = unique_temp_dir("present-b");
    let (_a, b) = pair_of_with_blob_roots(&vault, a_root, b_root.clone()).await;

    // B already holds both blobs locally (fetched out of band earlier).
    let audio_hash = b.store.blob_store().put_bytes(b"peer audio bytes").unwrap();
    let image_hash = b.store.blob_store().put_bytes(b"peer image bytes").unwrap();
    assert_eq!(audio_hash, content_hash(b"peer audio bytes"));
    assert_eq!(image_hash, content_hash(b"peer image bytes"));

    // A capture arrives carrying ONLY hashes (no device-local paths).
    let mut capture = sample_capture(&capture_id, "Title", "body");
    capture.audio_path = Some("/remote/phone/voice.wav".to_owned());
    capture.audio_asset = Some(audio_hash.clone());
    capture.image_asset = Some(image_hash.clone());
    let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
    let outcome = b
        .service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    assert_eq!(outcome.applied, 1);

    // The DB row holds the hashes plus this device's resolved audio path
    // (the remote locator never lands).
    let row = b
        .store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.audio_asset.as_deref(), Some(audio_hash.as_str()));
    assert_eq!(row.image_asset.as_deref(), Some(image_hash.as_str()));
    let audio_blob = b.store.blob_store().get_path(&audio_hash).unwrap();
    let image_blob = b.store.blob_store().get_path(&image_hash).unwrap();
    assert_eq!(
        row.audio_path.as_deref(),
        audio_blob.to_str(),
        "peer's audio_path stripped; local blob path resolved instead"
    );

    // Reads resolve both hashes to local blob paths.
    let data = b.store.load_workspace().await.unwrap();
    let loaded = data
        .captures
        .iter()
        .find(|c| c.id == capture_id.as_str())
        .expect("peer capture loads");
    assert_eq!(loaded.audio_path.as_deref(), audio_blob.to_str());
    assert_eq!(loaded.image_asset.as_deref(), image_blob.to_str());

    let _ = std::fs::remove_dir_all(&b_root);
}

#[tokio::test]
async fn peer_receive_without_local_blobs_degrades_gracefully() {
    use crate::services::core::crypto::content_hash;

    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let a_root = unique_temp_dir("missing-a");
    let b_root = unique_temp_dir("missing-b");
    let (_a, b) = pair_of_with_blob_roots(&vault, a_root, b_root.clone()).await;

    let audio_hash = content_hash(b"unfetched audio");
    let image_hash = content_hash(b"unfetched image");
    let mut capture = sample_capture(&capture_id, "Title", "body");
    capture.audio_asset = Some(audio_hash.clone());
    capture.image_asset = Some(image_hash.clone());
    let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
    let outcome = b
        .service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    assert_eq!(outcome.applied, 1, "missing blobs never reject the sync");

    let row = b
        .store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.audio_asset.as_deref(), Some(audio_hash.as_str()));
    assert_eq!(row.audio_path, None, "no fabricated local path");

    let data = b.store.load_workspace().await.unwrap();
    let loaded = data
        .captures
        .iter()
        .find(|c| c.id == capture_id.as_str())
        .expect("peer capture loads without blobs");
    assert_eq!(loaded.audio_path, None);
    assert_eq!(
        loaded.image_asset.as_deref(),
        Some(image_hash.as_str()),
        "unfetched image stays the hash instead of erroring"
    );

    // Once the blob is fetched locally, the very next read resolves it.
    b.store.blob_store().put_bytes(b"unfetched audio").unwrap();
    let data = b.store.load_workspace().await.unwrap();
    let loaded = data
        .captures
        .iter()
        .find(|c| c.id == capture_id.as_str())
        .expect("peer capture still loads");
    let audio_blob = b.store.blob_store().get_path(&audio_hash).unwrap();
    assert_eq!(loaded.audio_path.as_deref(), audio_blob.to_str());

    let _ = std::fs::remove_dir_all(&b_root);
}

#[tokio::test]
async fn pairing_code_is_stable_round_trips_and_pairs_the_peer() {
    use crate::services::core::crypto::DeviceIdentity;
    use crate::services::core::pairing::PairingPayload;

    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, b) = pair_of(&vault).await;

    // Local code: stable across loads, ESSA2-prefixed (compact v2; v1 still decodes), 8-hex fingerprint.
    let (code, fingerprint) = a.service.local_pairing_code().unwrap();
    let (code2, fingerprint2) = a.service.local_pairing_code().unwrap();
    assert_eq!(code, code2, "pairing code is stable for one identity");
    assert_eq!(fingerprint, fingerprint2);
    assert!(code.starts_with("ESSA2:"));
    assert_eq!(fingerprint.len(), 9);
    assert_eq!(
        PeerSyncService::fingerprint_for_code(&code).unwrap(),
        fingerprint
    );

    // The payload decodes back to A's device and vault.
    let payload = PeerSyncService::decode_pairing_code(&code).unwrap();
    assert_eq!(payload.device_id.as_str(), a.device);
    assert_eq!(payload.label, DEFAULT_DEVICE_LABEL);
    assert_eq!(
        payload.vault().unwrap().as_bytes(),
        vault.as_bytes(),
        "one scan carries the shared vault"
    );

    // B pairs from A's pasted code; the registration lists A.
    let PairFromCodeOutcome::Paired(row) = b.service.pair_from_pairing_code(&code).await.unwrap()
    else {
        panic!("same-vault pairing must register the peer");
    };
    assert_eq!(row.device_id, a.device);
    let paired = b.service.list_paired().await.unwrap();
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].device_id, a.device);

    // Self-pairing is rejected; garbage codes decode-error honestly.
    let own = b.service.local_pairing_code().unwrap().0;
    let err = b.service.pair_from_pairing_code(&own).await.unwrap_err();
    assert!(err.to_string().contains("belongs to this device"));
    for bad in ["https://example.com", "ESSA1:!!!!", ""] {
        let err = PeerSyncService::decode_pairing_code(bad).unwrap_err();
        assert!(
            err.to_string().contains("invalid pairing code"),
            "{bad:?} -> {err}"
        );
    }

    // A hand-built payload with node/server coordinates persists them.
    let crafted = PairingPayload::new(
        "Pixel 8",
        DeviceId::parse("c1c2c3c4c5c6c7c8").unwrap(),
        &DeviceIdentity::generate(),
        &vault,
        Some("node-xyz".to_owned()),
        Some("https://sync.example.com".to_owned()),
    )
    .encode()
    .unwrap();
    let PairFromCodeOutcome::Paired(row) =
        b.service.pair_from_pairing_code(&crafted).await.unwrap()
    else {
        panic!("crafted same-vault pairing must register the peer");
    };
    assert_eq!(row.label, "Pixel 8");
    assert_eq!(row.node_id.as_deref(), Some("node-xyz"));
    assert_eq!(row.server_url.as_deref(), Some("https://sync.example.com"));
    let paired = b.service.list_paired().await.unwrap();
    assert!(paired.iter().any(|p| p.device_id == row.device_id));

    // load_info aggregates identity, code, paired list, and event count.
    let info = b.service.load_info().await.unwrap();
    assert_eq!(info.device_id, b.device);
    assert!(info.pairing_code.starts_with("ESSA2:"));
    assert_eq!(info.paired_devices.len(), 2);
    assert!(info.sealed_event_count >= 0);
    let debug = format!("{info:?}");
    assert!(
        !debug.contains(&info.pairing_code),
        "Debug redacts pairing code"
    );
    assert!(debug.contains("[redacted]"));
}

#[tokio::test]
async fn task_delete_tombstones_and_query_filters_hide_it() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, b) = pair_of(&vault).await;
    let task_id = EntityId::new();
    let task = Task {
        id: task_id.clone(),
        source_id: LOCAL_SOURCE_ID.to_owned(),
        title: "Buy milk".to_owned(),
        due_at: None,
        due_label: "tomorrow".to_owned(),
        status: TaskStatus::Upcoming,
        capture_id: None,
        stamp: SyncStamp::legacy(),
    };
    let seed = SyncEvent::task_upsert(&vault, &task).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b.service.apply_peer_batch(&[seed]).await.unwrap();
    // A permanently removes the task (UUID id → D8 tombstone + delete op).
    assert!(
        a.store
            .delete_task(LOCAL_SOURCE_ID, task_id.as_str())
            .await
            .unwrap()
    );
    let stamp = stamp_of(a.store.as_ref(), "task", task_id.as_str())
        .await
        .unwrap();
    assert!(stamp.deleted, "local purge leaves a tombstone stub");
    let visible = a
        .store
        .database()
        .list_tasks(LOCAL_SOURCE_ID, None)
        .await
        .unwrap();
    assert!(
        visible.iter().all(|task| task.task_id != task_id.as_str()),
        "tombstone=0 filtering hides the stub from queries"
    );
    let a_events = export_all(&a, &b.device).await;
    b.service.apply_peer_batch(&a_events).await.unwrap();
    let stamp = stamp_of(b.store.as_ref(), "task", task_id.as_str())
        .await
        .unwrap();
    assert!(
        stamp.deleted,
        "peer tombstones the row instead of hard-deleting"
    );
    let visible = b
        .store
        .database()
        .list_tasks(LOCAL_SOURCE_ID, None)
        .await
        .unwrap();
    assert!(visible.iter().all(|task| task.task_id != task_id.as_str()));
}

#[tokio::test]
async fn tombstone_gc_requires_quorum_until_ack_or_unpair() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, b) = pair_of(&vault).await;
    let capture_id = EntityId::new();
    let seed =
        SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body")).unwrap();
    a.service.apply_peer_batch(&[seed]).await.unwrap();
    assert!(
        a.store
            .delete_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
    );
    let delete_event_id = a_events_delete_id(&a).await;

    // Peer B is paired but has not acked the delete: quorum unmet.
    a.service
        .pair_device(&PairedDeviceRow {
            device_id: b.device.clone(),
            label: "phone".to_owned(),
            node_id: None,
            server_url: None,
        })
        .await
        .unwrap();
    assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 0);
    assert!(
        stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
            .await
            .is_some()
    );

    // B acks the delete event: the quorum is met and the stub is pruned.
    assert!(a.service.ack(&b.device, &delete_event_id).await.unwrap());
    assert!(a.service.cursor(&b.device).await.unwrap() > 0);
    assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 1);
    assert!(
        stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
            .await
            .is_none()
    );

    // Unpair quorum: a second tombstone with an unpaired peer prunes
    // immediately (a lost phone cannot pin tombstones forever).
    let capture_id = EntityId::new();
    let seed =
        SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body")).unwrap();
    a.service.apply_peer_batch(&[seed]).await.unwrap();
    assert!(
        a.store
            .delete_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
    );
    assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 0);
    assert!(a.service.unpair_device(&b.device).await.unwrap());
    assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 1);
    assert!(
        stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
            .await
            .is_none()
    );
}

async fn a_events_delete_id(a: &Peer) -> String {
    let events = export_all(a, "nonexistent-peer").await;
    events
        .iter()
        .find(|event| event.op == Op::Delete)
        .expect("delete event in log")
        .event_id
        .as_str()
        .to_owned()
}

#[tokio::test]
async fn wrong_vault_events_are_rejected_without_touching_rows() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let other_vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let seed =
        SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body")).unwrap();
    a.service.apply_peer_batch(&[seed]).await.unwrap();
    // A foreign vault's device tries to push a capture under another key.
    let foreign = SyncEvent::capture_upsert(
        &other_vault,
        &sample_capture(&capture_id, "Foreign", "injected"),
    )
    .unwrap();
    let foreign_event_id = foreign.event_id.as_str().to_owned();
    let outcome = b
        .service
        .apply_peer_batch(std::slice::from_ref(&foreign))
        .await
        .unwrap();
    assert_eq!(outcome.rejected, 1);
    assert_eq!(outcome.applied, 0);
    assert_eq!(outcome.stale, 0);
    assert_eq!(outcome.failures[0].event_id, foreign_event_id);
    assert_eq!(title_of(b.store.as_ref(), capture_id.as_str()).await, None);
}

#[tokio::test]
async fn inbound_apply_keeps_local_rows_quietly_local() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, b) = pair_of(&vault).await;
    let capture_id = EntityId::new();
    let capture_id_str = capture_id.as_str().to_owned();
    let seed =
        SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body")).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b.service.apply_peer_batch(&[seed]).await.unwrap();
    let sync_state: String =
        sqlx::query_scalar("SELECT sync_state FROM captures WHERE capture_id = ?")
            .bind(&capture_id_str)
            .fetch_one(b.store.database().pool())
            .await
            .unwrap();
    assert_eq!(
        sync_state,
        crate::database::SYNC_STATE_LOCAL_ONLY,
        "peer applies stay quiet locally"
    );
}

#[tokio::test]
async fn pairing_payload_carries_persisted_node_id_and_real_x25519() {
    use crate::services::core::crypto::DeviceIdentity;

    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, _b) = pair_of(&vault).await;
    let payload = a.service.local_pairing_payload().unwrap();
    let identity = a.service.identity();
    assert!(payload.node_id.is_some());
    assert_eq!(payload.node_id, identity.node_id());
    assert_eq!(
        payload.peer_public().unwrap(),
        identity.device_identity().public_bytes(),
        "payload carries the real persisted X25519 public key"
    );
    assert_ne!(
        payload.peer_public().unwrap(),
        DeviceIdentity::from_secret(*vault.as_bytes()).public_bytes(),
        "X25519 identity is persisted per device, not derived from the vault"
    );
}

#[tokio::test]
async fn pairing_qr_svg_emits_valid_svg_with_theme_colors() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, _b) = pair_of(&vault).await;
    let svg = a.service.pairing_qr_svg("#111111", "#ffffff").unwrap();
    let text = String::from_utf8(svg).unwrap();
    assert!(text.starts_with("<?xml"), "svg prolog: {text:.40}");
    assert!(text.contains("<svg"));
    assert!(text.contains("#111111"), "dark color used: {text:.120}");
    assert!(text.contains("#ffffff"), "light color used");
    // Bare rrggbb (no '#') is accepted too.
    assert!(a.service.pairing_qr_svg("000000", "eeeeee").is_ok());
    // Garbage colors are honest errors, never panics.
    assert!(a.service.pairing_qr_svg("#gggggg", "#ffffff").is_err());
    assert!(a.service.pairing_qr_svg("red", "#ffffff").is_err());
}

fn peer_of(store: Arc<SpaceStore>) -> Peer {
    Peer {
        device: store.sync_identity().device_id().as_str().to_owned(),
        service: PeerSyncService::new(Arc::clone(&store)),
        store,
    }
}

#[tokio::test]
async fn vault_mismatch_adopts_peer_vault_on_pristine_device() {
    let vault_a = crate::services::core::crypto::VaultKey::generate();
    let vault_b = crate::services::core::crypto::VaultKey::generate();
    let a = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_a)).await);
    let b = peer_of(open_store(test_identity("b1b2b3b4b5b6b7b8", &vault_b)).await);
    let node_before = b.service.identity().node_id();
    let code = a.service.local_pairing_code().unwrap().0;

    // B has only seeded samples: adoption is allowed (ADR-0007 §4).
    let PairFromCodeOutcome::Paired(row) = b.service.pair_from_pairing_code(&code).await.unwrap()
    else {
        panic!("empty-device adoption must register the peer");
    };
    assert_eq!(row.device_id, a.device);
    assert_eq!(
        b.service.identity().vault().as_bytes(),
        vault_a.as_bytes(),
        "peer vault adopted in place"
    );
    assert_eq!(
        b.service.identity().node_id(),
        node_before,
        "device endpoint identity survives adoption"
    );
    assert_eq!(
        b.service
            .local_pairing_payload()
            .unwrap()
            .vault()
            .unwrap()
            .as_bytes(),
        vault_a.as_bytes()
    );
}

#[tokio::test]
async fn vault_mismatch_with_user_data_reports_conflict() {
    let vault_a = crate::services::core::crypto::VaultKey::generate();
    let vault_c = crate::services::core::crypto::VaultKey::generate();
    let a = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_a)).await);
    let c = peer_of(open_store(test_identity("c1c2c3c4c5c6c7c8", &vault_c)).await);
    // C holds a real (UUID) user capture + sealed sync event.
    let capture_id = EntityId::new();
    let seed =
        SyncEvent::capture_upsert(&vault_c, &sample_capture(&capture_id, "Mine", "body")).unwrap();
    c.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    let (code, fingerprint) = a.service.local_pairing_code().unwrap();

    // Both sides hold data: a typed conflict, no side effects.
    let outcome = c.service.pair_from_pairing_code(&code).await.unwrap();
    assert_eq!(
        outcome,
        PairFromCodeOutcome::VaultConflict(VaultConflict {
            label: DEFAULT_DEVICE_LABEL.to_owned(),
            device_id: a.device.clone(),
            fingerprint,
        })
    );
    assert_eq!(c.service.identity().vault().as_bytes(), vault_c.as_bytes());
    assert!(c.service.list_paired().await.unwrap().is_empty());
}

/// ADR-0090 merge fixture: desktop C (`vault_c`) holds a sealed user
/// capture; peer A offers its code under `vault_a`.
async fn vault_conflict_fixture() -> (Peer, Peer, EntityId, String) {
    let vault_a = crate::services::core::crypto::VaultKey::generate();
    let vault_c = crate::services::core::crypto::VaultKey::generate();
    let a = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_a)).await);
    let c = peer_of(open_store(test_identity("c1c2c3c4c5c6c7c8", &vault_c)).await);
    let capture_id = EntityId::new();
    let seed =
        SyncEvent::capture_upsert(&vault_c, &sample_capture(&capture_id, "Mine", "body")).unwrap();
    c.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    let code = a.service.local_pairing_code().unwrap().0;
    (a, c, capture_id, code)
}

#[tokio::test]
async fn vault_merge_reseals_log_and_pairs_under_peer_vault() {
    let (a, c, capture_id, code) = vault_conflict_fixture().await;
    let vault_a = a.service.identity().vault().clone();
    let vault_c_before = c.service.identity().vault().clone();
    let payloads_before: Vec<(String, String)> = c
        .store
        .database()
        .list_all_sync_events()
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.event_id, row.payload_json))
        .collect();
    assert_eq!(payloads_before.len(), 1);
    let count_before = c.service.sealed_event_count().await.unwrap();

    let row = c.service.merge_and_pair_from_code(&code).await.unwrap();
    assert_eq!(row.device_id, a.device);
    assert_eq!(
        c.service.identity().vault().as_bytes(),
        vault_a.as_bytes(),
        "peer vault adopted after the re-seal"
    );
    let paired = c.service.list_paired().await.unwrap();
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].device_id, a.device);

    // Records kept; only envelopes changed (same ids, same count).
    assert_eq!(
        title_of(c.store.as_ref(), capture_id.as_str()).await,
        Some("Mine".to_owned())
    );
    assert_eq!(c.service.sealed_event_count().await.unwrap(), count_before);
    let rows_after = c.store.database().list_all_sync_events().await.unwrap();
    assert_eq!(rows_after.len(), payloads_before.len());
    for (before, after) in payloads_before.iter().zip(rows_after.iter()) {
        assert_eq!(before.0, after.event_id, "event ids preserved");
        assert_ne!(before.1, after.payload_json, "envelope re-sealed");
    }

    // Every logged payload now opens under the peer vault (and not
    // the retired one).
    let events = c.service.export_batch(0, None, 1024).await.unwrap();
    assert_eq!(events.len(), 1);
    let opened: Capture = events[0].open(&vault_a).unwrap();
    assert_eq!(opened.title, "Mine");
    assert!(events[0].open::<Capture>(&vault_c_before).is_err());
}

#[tokio::test]
async fn vault_merge_rollback_on_corrupt_event_leaves_everything_untouched() {
    let (_a, c, capture_id, code) = vault_conflict_fixture().await;
    let vault_c = c.service.identity().vault().clone();
    // Corrupt the sole payload's ciphertext (valid envelope JSON,
    // unopenable under any vault): the merge must abort untouched.
    let rows = c.store.database().list_all_sync_events().await.unwrap();
    sqlx::query(
        "UPDATE sync_events SET payload_json = \
             '{\"v\":1,\"nonce\":\"AAAAAAAAAAAAAAAA\",\"ciphertext\":\"AAAA\"}' \
             WHERE event_id = ?",
    )
    .bind(&rows[0].event_id)
    .execute(c.store.database().pool())
    .await
    .unwrap();
    let baseline: Vec<(String, String)> = c
        .store
        .database()
        .list_all_sync_events()
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.event_id, row.payload_json))
        .collect();

    let err = c.service.merge_and_pair_from_code(&code).await.unwrap_err();
    assert!(
        err.to_string().contains("vault merge aborted"),
        "honest abort: {err}"
    );
    assert_eq!(c.service.identity().vault().as_bytes(), vault_c.as_bytes());
    assert!(c.service.list_paired().await.unwrap().is_empty());
    let after: Vec<(String, String)> = c
        .store
        .database()
        .list_all_sync_events()
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.event_id, row.payload_json))
        .collect();
    assert_eq!(after, baseline, "log untouched on abort");
    assert_eq!(
        title_of(c.store.as_ref(), capture_id.as_str()).await,
        Some("Mine".to_owned())
    );
}

#[tokio::test]
async fn erase_and_pair_wipes_workspace_and_adopts_peer_vault() {
    let (a, c, capture_id, code) = vault_conflict_fixture().await;
    let vault_a = a.service.identity().vault().clone();
    // A pre-existing pairing from the old vault must not survive.
    c.service
        .pair_device(&PairedDeviceRow {
            device_id: "d1d2d3d4d5d6d7d8".to_owned(),
            label: "Old phone".to_owned(),
            node_id: None,
            server_url: None,
        })
        .await
        .unwrap();

    let row = c.service.erase_and_pair_from_code(&code).await.unwrap();
    assert_eq!(row.device_id, a.device);
    assert_eq!(
        c.service.identity().vault().as_bytes(),
        vault_a.as_bytes(),
        "peer vault adopted"
    );
    assert_eq!(
        title_of(c.store.as_ref(), capture_id.as_str()).await,
        None,
        "local user capture wiped"
    );
    assert_eq!(c.service.sealed_event_count().await.unwrap(), 0);
    let data = c.store.load_workspace().await.unwrap();
    assert!(data.captures.is_empty(), "workspace empty after erase");
    assert!(data.tasks.is_empty());
    assert!(data.collections.is_empty());
    let paired = c.service.list_paired().await.unwrap();
    assert_eq!(paired.len(), 1, "only the new peer is paired");
    assert_eq!(paired[0].device_id, a.device);
}

// -- ADR-0110 (mobile) vault-key recovery & rotation ----------------------

fn recovery_passphrase() -> &'static str {
    "Tr0ub4dor&3-morning"
}

async fn sealed_recovery_envelope(peer: &Peer) -> String {
    peer.service
        .seal_recovery_envelope(recovery_passphrase())
        .await
        .unwrap()
}

async fn seeded_recovery_peer(device_hex: &str, vault: &VaultKey) -> Peer {
    let peer = peer_of(open_store(test_identity(device_hex, vault)).await);
    let capture_id = EntityId::new();
    let seed =
        SyncEvent::capture_upsert(vault, &sample_capture(&capture_id, "Mine", "body")).unwrap();
    peer.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    peer
}

#[tokio::test]
async fn recovery_export_seals_the_current_vault_and_refuses_weak_passphrases() {
    let vault = VaultKey::generate();
    let peer = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault)).await);
    // The shared core's floors: too short, and long-but-weak (invariant 2).
    assert!(peer.service.seal_recovery_envelope("short").await.is_err());
    assert!(
        peer.service
            .seal_recovery_envelope("aaaaaaaaaaaa")
            .await
            .is_err()
    );

    let envelope = sealed_recovery_envelope(&peer).await;
    assert!(envelope.contains("ESSAKEY1"));
    // No oracle / no leak: the envelope carries neither the passphrase nor
    // any raw key material — only sealed ciphertext + public parameters.
    assert!(!envelope.contains(recovery_passphrase()));
    let recovered = open_vault_recovery(&envelope, recovery_passphrase()).unwrap();
    assert_eq!(recovered.vault_key.as_bytes(), vault.as_bytes());
    assert_eq!(recovered.device_id.as_str(), peer.device);
    assert!(recovered.created_at.ends_with('Z'));
}

#[tokio::test]
async fn recovery_export_writes_one_essencia_key_file_at_the_chosen_path() {
    let vault = VaultKey::generate();
    let peer = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault)).await);
    let dir = unique_temp_dir("recovery-export");
    let path = dir.join(".essencia-key");
    let summary = peer
        .service
        .export_recovery_key(recovery_passphrase(), path.to_str().unwrap())
        .await
        .unwrap();
    assert!(
        summary.contains(".essencia-key"),
        "honest summary: {summary}"
    );
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("ESSAKEY1"));
    let recovered = open_vault_recovery(&written, recovery_passphrase()).unwrap();
    assert_eq!(recovered.vault_key.as_bytes(), vault.as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn recovery_restore_adopts_directly_on_a_pristine_workspace() {
    let vault_src = VaultKey::generate();
    let src = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_src)).await);
    let envelope = sealed_recovery_envelope(&src).await;

    let dst = peer_of(open_store(test_identity("d1d2d3d4d5d6d7d8", &VaultKey::generate())).await);
    match dst
        .service
        .restore_recovery_key(&envelope, recovery_passphrase())
        .await
        .unwrap()
    {
        RecoveryRestoreProbe::Adopted {
            source_device,
            created_at,
        } => {
            assert_eq!(source_device, src.device);
            assert!(created_at.ends_with('Z'));
        }
        other => panic!("pristine workspace must adopt directly: {other:?}"),
    }
    assert_eq!(
        dst.service.identity().vault().as_bytes(),
        vault_src.as_bytes(),
        "restored key adopted"
    );
}

#[tokio::test]
async fn recovery_restore_with_local_data_raises_the_choice_and_merge_reseals() {
    let vault_src = VaultKey::generate();
    let src = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_src)).await);
    let envelope = sealed_recovery_envelope(&src).await;

    let vault_dst = VaultKey::generate();
    let dst = seeded_recovery_peer("d1d2d3d4d5d6d7d8", &vault_dst).await;

    match dst
        .service
        .restore_recovery_key(&envelope, recovery_passphrase())
        .await
        .unwrap()
    {
        RecoveryRestoreProbe::NeedsChoice {
            source_device,
            sealed_events,
            ..
        } => {
            assert_eq!(source_device, src.device);
            assert_eq!(sealed_events, 1);
        }
        other => panic!("local data must raise the choice: {other:?}"),
    }
    // Invariant 5: nothing changed until the user chooses.
    assert_eq!(
        dst.service.identity().vault().as_bytes(),
        vault_dst.as_bytes()
    );

    let resealed = dst
        .service
        .merge_recovery_log(&envelope, recovery_passphrase())
        .await
        .unwrap();
    assert_eq!(resealed, 1);
    assert_eq!(
        dst.service.identity().vault().as_bytes(),
        vault_src.as_bytes(),
        "restored key adopted after the re-seal"
    );
    // Records kept; only envelopes changed and they open under the restored
    // key (and not the retired one).
    let rows = dst.store.database().list_all_sync_events().await.unwrap();
    assert_eq!(rows.len(), 1);
    let events = dst.service.export_batch(0, None, 1024).await.unwrap();
    let opened: Capture = events[0].open(&vault_src).unwrap();
    assert_eq!(opened.title, "Mine");
    assert!(events[0].open::<Capture>(&vault_dst).is_err());
}

#[tokio::test]
async fn recovery_restore_erase_wipes_adopts_and_wrong_passphrase_aborts_first() {
    let vault_src = VaultKey::generate();
    let src = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_src)).await);
    let envelope = sealed_recovery_envelope(&src).await;

    let vault_dst = VaultKey::generate();
    let dst = seeded_recovery_peer("d1d2d3d4d5d6d7d8", &vault_dst).await;
    // A pre-existing pairing must not survive the erase.
    dst.service
        .pair_device(&PairedDeviceRow {
            device_id: "b1b2b3b4b5b6b7b8".to_owned(),
            label: "Old phone".to_owned(),
            node_id: None,
            server_url: None,
        })
        .await
        .unwrap();

    // A wrong passphrase aborts before anything destructive (one honest
    // `Invalid` text — no oracle).
    let err = dst
        .service
        .erase_and_adopt_recovery_key(&envelope, "Tr0ub4dor&3-night")
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("not a valid ESSAKEY1 envelope"),
        "one honest failure: {err}"
    );
    assert_eq!(
        dst.service.identity().vault().as_bytes(),
        vault_dst.as_bytes()
    );
    assert!(!dst.service.list_paired().await.unwrap().is_empty());

    dst.service
        .erase_and_adopt_recovery_key(&envelope, recovery_passphrase())
        .await
        .unwrap();
    assert_eq!(
        dst.service.identity().vault().as_bytes(),
        vault_src.as_bytes(),
        "restored key adopted"
    );
    assert_eq!(dst.service.sealed_event_count().await.unwrap(), 0);
    assert!(dst.service.list_paired().await.unwrap().is_empty());
    let data = dst.store.load_workspace().await.unwrap();
    assert!(data.captures.is_empty(), "workspace empty after erase");
}

#[tokio::test]
async fn rotate_reseals_log_issues_fresh_key_and_clears_pairings() {
    let vault = VaultKey::generate();
    let dst = seeded_recovery_peer("d1d2d3d4d5d6d7d8", &vault).await;
    // A pairing under the old vault must be cleared by the rotation.
    dst.service
        .pair_device(&PairedDeviceRow {
            device_id: "b1b2b3b4b5b6b7b8".to_owned(),
            label: "Old phone".to_owned(),
            node_id: None,
            server_url: None,
        })
        .await
        .unwrap();

    let resealed = dst.service.rotate_vault_key().await.unwrap();
    assert_eq!(resealed, 1);
    let new_vault = dst.service.identity().vault().clone();
    assert_ne!(new_vault.as_bytes(), vault.as_bytes(), "fresh 32-byte key");
    assert_eq!(
        new_vault.as_bytes().len(),
        crate::services::core::crypto::KEY_LEN
    );

    // The log re-sealed atomically under the new key; records kept.
    let events = dst.service.export_batch(0, None, 1024).await.unwrap();
    assert_eq!(events.len(), 1);
    let opened: Capture = events[0].open(&new_vault).unwrap();
    assert_eq!(opened.title, "Mine");
    assert!(events[0].open::<Capture>(&vault).is_err());
    // Peers paired under the old key are cleared: re-pair through the new code.
    assert!(dst.service.list_paired().await.unwrap().is_empty());
    // The new pairing code carries the fresh key.
    let (code, _) = dst.service.local_pairing_code().unwrap();
    let decoded = PeerSyncService::decode_pairing_code(&code).unwrap();
    assert_eq!(decoded.vault().unwrap().as_bytes(), new_vault.as_bytes());
}

async fn bind_live_pair(
    a: &Peer,
    b: &Peer,
) -> (
    crate::integrations::peer_transport::PeerEndpoint,
    crate::integrations::peer_transport::PeerEndpoint,
) {
    use crate::integrations::peer_transport::{
        advertise_endpoint, bind_memory_endpoint, memory_lookup,
    };
    let lookup = memory_lookup();
    let endpoint_a = bind_memory_endpoint(&lookup, a.service.identity().iroh_secret_key())
        .await
        .unwrap();
    let endpoint_b = bind_memory_endpoint(&lookup, b.service.identity().iroh_secret_key())
        .await
        .unwrap();
    assert_eq!(
        endpoint_a.id().to_string(),
        a.service.identity().node_id().unwrap()
    );
    assert_eq!(
        endpoint_b.id().to_string(),
        b.service.identity().node_id().unwrap()
    );
    advertise_endpoint(&lookup, &endpoint_a);
    advertise_endpoint(&lookup, &endpoint_b);
    a.service
        .pair_device(&PairedDeviceRow {
            device_id: b.device.clone(),
            label: "peer b".to_owned(),
            node_id: Some(endpoint_b.id().to_string()),
            server_url: None,
        })
        .await
        .unwrap();
    b.service
        .pair_device(&PairedDeviceRow {
            device_id: a.device.clone(),
            label: "peer a".to_owned(),
            node_id: Some(endpoint_a.id().to_string()),
            server_url: None,
        })
        .await
        .unwrap();
    (endpoint_a, endpoint_b)
}

#[tokio::test]
async fn live_two_endpoint_iroh_sync_exchanges_events_and_blobs() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let a_root = unique_temp_dir("live-a");
    let b_root = unique_temp_dir("live-b");
    let (a, b) = pair_of_with_blob_roots(&vault, a_root.clone(), b_root.clone()).await;

    // A holds a blob; a capture referencing it is seeded on both
    // devices (B's row carries the hash, B lacks the bytes).
    let blob_bytes = b"live iroh sync audio bytes".to_vec();
    let blob_hash = a.store.blob_store().put_bytes(&blob_bytes).unwrap();
    let capture_id = EntityId::new();
    let mut capture = sample_capture(&capture_id, "Title", "body");
    capture.audio_asset = Some(blob_hash.clone());
    let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b.service.apply_peer_batch(&[seed]).await.unwrap();
    assert!(!b.store.blob_store().exists(&blob_hash));

    // A edits locally: a fresh sealed event for the wire.
    a.store
        .update_capture_content(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "Title",
            "edited over iroh",
        )
        .await
        .unwrap();

    let (endpoint_a, endpoint_b) = bind_live_pair(&a, &b).await;
    let node_a = endpoint_a.id().to_string();
    let session = async {
        tokio::join!(
            a.service.serve_peer_once(&endpoint_a),
            b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
        )
    };
    let (serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(60), session)
        .await
        .expect("live session completes");
    let serve = serve.expect("serve session ok");
    let dial = dial.expect("dial session ok");
    assert!(serve.events_sent >= 1, "serve sent events: {serve:?}");
    assert!(dial.applied >= 1, "dial applied events: {dial:?}");
    assert_eq!(serve.blobs_sent, 1);
    assert_eq!(dial.blobs_received, 1);

    let row = b
        .store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.body, "edited over iroh", "sealed edit crossed the wire");
    assert_eq!(
        b.store.blob_store().verify_and_read(&blob_hash).unwrap(),
        blob_bytes,
        "BLAKE3 blob crossed the wire and verified"
    );

    // Resume: cursors advanced on Ack, second session sends nothing.
    let session2 = async {
        tokio::join!(
            a.service.serve_peer_once(&endpoint_a),
            b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
        )
    };
    let (serve2, dial2) = tokio::time::timeout(std::time::Duration::from_secs(60), session2)
        .await
        .expect("second live session completes");
    assert_eq!(serve2.expect("serve2 ok").events_sent, 0);
    assert_eq!(dial2.expect("dial2 ok").events_sent, 0);

    let _ = std::fs::remove_dir_all(&a_root);
    let _ = std::fs::remove_dir_all(&b_root);
}

#[tokio::test]
async fn sync_prefs_lww_converges_and_stale_write_is_logged_not_applied() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, b) = pair_of(&vault).await;

    // Defaults on both sides before any write lands.
    assert_eq!(
        a.service.load_sync_prefs().await.unwrap(),
        SyncPrefs::defaults()
    );
    assert_eq!(
        b.service.load_sync_prefs().await.unwrap(),
        SyncPrefs::defaults()
    );

    // A turns images off and opts into relay; the singleton event
    // converges B (relay included).
    a.store.save_sync_prefs(false, true, true).await.unwrap();
    let first = export_all(&a, &b.device).await;
    assert!(
        first.iter().any(|e| e.entity_kind == EntityKind::SyncPrefs),
        "prefs event is in the outbound log"
    );
    let outcome = b.service.apply_peer_batch(&first).await.unwrap();
    assert!(outcome.applied >= 1, "prefs applied: {outcome:?}");
    let prefs_b = b.service.load_sync_prefs().await.unwrap();
    assert!(
        !prefs_b.sync_images && prefs_b.sync_audio && prefs_b.allow_relay,
        "B converged incl. relay opt-in"
    );

    // B turns audio off and relay back off (its clock observed A's
    // stamp, so this write is newer); A converges on the way back.
    b.store.save_sync_prefs(false, false, false).await.unwrap();
    let second = export_all(&b, &a.device).await;
    a.service.apply_peer_batch(&second).await.unwrap();
    let prefs_a = a.service.load_sync_prefs().await.unwrap();
    assert!(
        !prefs_a.sync_images && !prefs_a.sync_audio && !prefs_a.allow_relay,
        "A converged incl. relay opt-out"
    );

    // Re-delivering A's older write is stale: logged, not applied.
    let stale = first
        .iter()
        .filter(|e| e.entity_kind == EntityKind::SyncPrefs)
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(stale.len(), 1);
    let outcome = b.service.apply_peer_batch(&stale).await.unwrap();
    assert_eq!(outcome.stale, 1, "older prefs write loses LWW");
    let prefs_b = b.service.load_sync_prefs().await.unwrap();
    assert!(
        !prefs_b.sync_images && !prefs_b.sync_audio,
        "newer write kept"
    );

    // load_info carries the toggles for the settings panel.
    let info = b.service.load_info().await.unwrap();
    assert!(!info.sync_images && !info.sync_audio && !info.allow_relay);
}

#[tokio::test]
async fn live_post_batch_media_sync_honors_sync_prefs_toggles() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let a_root = unique_temp_dir("postbatch-a");
    let b_root = unique_temp_dir("postbatch-b");
    let (a, b) = pair_of_with_blob_roots(&vault, a_root.clone(), b_root.clone()).await;
    let (endpoint_a, endpoint_b) = bind_live_pair(&a, &b).await;
    let node_a = endpoint_a.id().to_string();

    // Stage 1: capture + blob exist ONLY on A. One session must
    // deliver both (post-batch dynamic exchange): B learns the
    // capture reference from the batch, then wants/receives the
    // blob in the same session.
    let blob_bytes = b"post-batch audio bytes".to_vec();
    let blob_hash = a.store.blob_store().put_bytes(&blob_bytes).unwrap();
    let capture_id = EntityId::new();
    let mut capture = sample_capture(&capture_id, "Media", "body");
    capture.audio_asset = Some(blob_hash.clone());
    let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    assert!(!b.store.blob_store().exists(&blob_hash));

    let session = async {
        tokio::join!(
            a.service.serve_peer_once(&endpoint_a),
            b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
        )
    };
    let (serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(60), session)
        .await
        .expect("stage-1 session completes");
    let serve = serve.expect("stage-1 serve ok");
    let dial = dial.expect("stage-1 dial ok");
    assert_eq!(
        serve.blobs_sent, 1,
        "blob sent in the same session: {serve:?}"
    );
    assert_eq!(
        dial.blobs_received, 1,
        "blob received in the same session: {dial:?}"
    );
    assert_eq!(
        b.store.blob_store().verify_and_read(&blob_hash).unwrap(),
        blob_bytes
    );

    // Stage 2: A turns audio sync OFF and adds a second capture+blob.
    // The prefs flip and the capture cross, but the blob is skipped.
    a.store.save_sync_prefs(true, false, false).await.unwrap();
    let blob2_bytes = b"skipped audio bytes".to_vec();
    let blob2_hash = a.store.blob_store().put_bytes(&blob2_bytes).unwrap();
    let capture2_id = EntityId::new();
    let mut capture2 = sample_capture(&capture2_id, "Media 2", "body 2");
    capture2.audio_asset = Some(blob2_hash.clone());
    let seed2 = SyncEvent::capture_upsert(&vault, &capture2).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed2))
        .await
        .unwrap();

    let session2 = async {
        tokio::join!(
            a.service.serve_peer_once(&endpoint_a),
            b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
        )
    };
    let (_serve2, dial2) = tokio::time::timeout(std::time::Duration::from_secs(60), session2)
        .await
        .expect("stage-2 session completes");
    let dial2 = dial2.expect("stage-2 dial ok");
    assert_eq!(
        dial2.blobs_received, 0,
        "audio off skips the blob: {dial2:?}"
    );
    assert!(
        !b.store.blob_store().exists(&blob2_hash),
        "skipped blob never landed"
    );
    let prefs_b = b.service.load_sync_prefs().await.unwrap();
    assert!(!prefs_b.sync_audio, "prefs flip crossed in stage 2");

    // Stage 3: toggling audio back ON backfills the skipped blob.
    a.store.save_sync_prefs(true, true, false).await.unwrap();
    let session3 = async {
        tokio::join!(
            a.service.serve_peer_once(&endpoint_a),
            b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
        )
    };
    let (_serve3, dial3) = tokio::time::timeout(std::time::Duration::from_secs(60), session3)
        .await
        .expect("stage-3 session completes");
    let dial3 = dial3.expect("stage-3 dial ok");
    assert_eq!(dial3.blobs_received, 1, "toggle-on backfills: {dial3:?}");
    assert_eq!(
        b.store.blob_store().verify_and_read(&blob2_hash).unwrap(),
        blob2_bytes
    );

    let _ = std::fs::remove_dir_all(&a_root);
    let _ = std::fs::remove_dir_all(&b_root);
}

#[tokio::test]
async fn live_endpoint_mismatch_is_rejected() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, b) = pair_of(&vault).await;
    let (endpoint_a, endpoint_b) = bind_live_pair(&a, &b).await;
    // Poison B's expectation of A's node id, then dial the real A.
    b.service
        .pair_device(&PairedDeviceRow {
            device_id: a.device.clone(),
            label: "peer a".to_owned(),
            node_id: Some("not-the-real-node".to_owned()),
            server_url: None,
        })
        .await
        .unwrap();
    let node_a = endpoint_a.id().to_string();
    let session = async {
        tokio::join!(
            a.service.serve_peer_once(&endpoint_a),
            b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
        )
    };
    let (_serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(30), session)
        .await
        .expect("mismatch session resolves");
    let error = dial.expect_err("mismatched endpoint must be rejected");
    assert!(
        error.0.contains("does not match the paired device"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn accept_incoming_pair_request_persists_decoded_public_key() {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (a, b) = pair_of(&vault).await;
    let public = [9u8; 32];
    let request = IncomingPairRequest {
        device_id: DeviceId::parse(&b.device).unwrap(),
        label: "Essencia Mobile".to_owned(),
        public_key_b64: URL_SAFE_NO_PAD.encode(public),
        node_id: "f".repeat(64),
    };
    let row = a
        .service
        .accept_incoming_pair_request(&request)
        .await
        .unwrap();
    assert_eq!(row.device_id, b.device);
    assert_eq!(row.label, "Essencia Mobile");
    assert_eq!(row.node_id.as_deref(), Some("f".repeat(64).as_str()));
    let paired = a.service.list_paired().await.unwrap();
    assert_eq!(paired.len(), 1, "accepted peer appears in the paired list");
    assert_eq!(paired[0].device_id, b.device);
    // The decoded X25519 public bytes landed in `paired_devices`.
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT x25519_public FROM paired_devices WHERE device_id = ?")
            .bind(&b.device)
            .fetch_one(a.store.database().pool())
            .await
            .unwrap();
    assert_eq!(stored, public.to_vec());

    // Malformed public keys reject and persist nothing new.
    let bad = IncomingPairRequest {
        public_key_b64: "not!base64!".to_owned(),
        ..request.clone()
    };
    let err = a
        .service
        .accept_incoming_pair_request(&bad)
        .await
        .expect_err("malformed public key must reject");
    assert!(err.0.contains("not valid base64"), "got: {err}");
    let short = IncomingPairRequest {
        public_key_b64: URL_SAFE_NO_PAD.encode([1u8; 16]),
        ..request
    };
    let err = a
        .service
        .accept_incoming_pair_request(&short)
        .await
        .expect_err("short public key must reject");
    assert!(err.0.contains("must be 32 bytes"), "got: {err}");
    assert_eq!(a.service.list_paired().await.unwrap().len(), 1);
}

#[tokio::test]
async fn synced_processing_status_resets_to_idle_on_newer_ai_stamp() {
    // Mobile -> Desktop sync safety (a): a capture left at `processing` is
    // reset to idle by a newer AI-stamped write on the peer, and the reset
    // lands on the receiver — the AI stamp group is strict last-writer-wins,
    // so an idle reset with a newer stamp always beats the older processing
    // stamp (never the reverse).
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let seed =
        SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body")).unwrap();
    a.service
        .apply_peer_batch(std::slice::from_ref(&seed))
        .await
        .unwrap();
    b.service.apply_peer_batch(&[seed]).await.unwrap();
    // B starts processing locally, then stops it: two AI stamps, the reset
    // newer (kept in distinct wall-clock milliseconds — the AI merge is a
    // strict `>`, so a same-ms tie would read as stale).
    b.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "B processing",
            None,
            None,
            "processing",
            false,
        )
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    b.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "B processing",
            None,
            None,
            DEFAULT_AI_STATUS,
            false,
        )
        .await
        .unwrap();
    // A never enriches (its AI stamp stays legacy), so both of B's events
    // carry newer AI stamps and A applies the idle reset.
    let b_events = export_all(&b, &a.device).await;
    let outcome = a.service.apply_peer_batch(&b_events).await.unwrap();
    assert_eq!(
        outcome.applied, 2,
        "processing stamp + idle reset both merge"
    );
    let row = a
        .store
        .database()
        .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.ai_status, DEFAULT_AI_STATUS,
        "the newer incoming AI stamp resets processing back to idle"
    );
    assert_eq!(row.summary, "B processing");
}

#[tokio::test]
async fn incoming_tombstone_wins_over_earlier_inflight_capture_payload() {
    // Mobile -> Desktop sync safety (b): a delete tombstone authored AFTER
    // an in-flight capture payload beats it. B receives the tombstone first,
    // then the earlier payload — the payload is stale on both stamp groups
    // and must never resurrect the deleted row.
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let record = CaptureRecord {
        id: capture_id.as_str().to_owned(),
        kind: crate::services::ServiceCaptureKind::Note,
        title: "In flight".to_owned(),
        summary: "In flight".to_owned(),
        body: "body".to_owned(),
        audio_duration: None,
        image_caption: None,
        image_asset: None,
        audio_path: None,
        transcript: None,
        ai_status: "processing".to_owned(),
        ai_discarded_image: false,
        tags: Vec::new(),
        links: Vec::new(),
        collection_ids: Vec::new(),
        related_ids: Vec::new(),
        created_label: String::new(),
        created_at: None,
        deleted_at: None,
    };
    a.store
        .save_capture(LOCAL_SOURCE_ID, &record)
        .await
        .expect("save capture on A");
    // A deletes right after exporting the in-flight payload: the tombstone
    // carries a strictly newer user stamp than the payload.
    a.store
        .delete_capture(LOCAL_SOURCE_ID, capture_id.as_str())
        .await
        .expect("delete on A");
    let events = export_all(&a, &b.device).await;
    assert_eq!(events.len(), 2, "in-flight payload + tombstone");
    assert_eq!(events[0].op, Op::Upsert);
    assert_eq!(events[1].op, Op::Delete);
    // Tombstone first, then the earlier in-flight payload.
    b.service.apply_peer_batch(&events[1..]).await.unwrap();
    let outcome = b.service.apply_peer_batch(&events[0..1]).await.unwrap();
    assert_eq!(
        outcome.applied, 0,
        "the earlier payload is stale against the newer tombstone"
    );
    let stamp = stamp_of(b.store.as_ref(), "capture", capture_id.as_str())
        .await
        .expect("capture stamp");
    assert!(
        stamp.deleted,
        "the tombstone wins over the earlier in-flight payload"
    );
}

#[tokio::test]
async fn peer_batch_apply_indexes_synced_transcript_and_tags_for_fts() {
    // ADR-0109 Phase 1 end-to-end: a capture saved on A carrying its own
    // tags and later enriched with a transcript exports as two events.
    // Applying that batch on B must make both the synced tag and the
    // synced transcript searchable immediately through the FTS5 index
    // (Rust-owned row rebuilds, no background job).
    let vault = crate::services::core::crypto::VaultKey::generate();
    let capture_id = EntityId::new();
    let (a, b) = pair_of(&vault).await;
    let record = CaptureRecord {
        id: capture_id.as_str().to_owned(),
        kind: crate::services::ServiceCaptureKind::Note,
        title: "Sync search".to_owned(),
        summary: "Sync search".to_owned(),
        body: "body".to_owned(),
        audio_duration: None,
        image_caption: None,
        image_asset: None,
        audio_path: None,
        transcript: None,
        ai_status: DEFAULT_AI_STATUS.to_owned(),
        ai_discarded_image: false,
        tags: vec!["synctag".to_owned()],
        links: Vec::new(),
        collection_ids: Vec::new(),
        related_ids: Vec::new(),
        created_label: String::new(),
        created_at: None,
        deleted_at: None,
    };
    a.store
        .save_capture(LOCAL_SOURCE_ID, &record)
        .await
        .expect("save capture on A");
    a.store
        .enrich_capture_ai(
            LOCAL_SOURCE_ID,
            capture_id.as_str(),
            "AI summary",
            Some("nebula spoken transcript"),
            None,
            "done",
            false,
        )
        .await
        .expect("enrich capture on A");
    let events = export_all(&a, &b.device).await;
    assert_eq!(events.len(), 2, "save + AI enrichment both export");
    b.service.apply_peer_batch(&events).await.unwrap();
    let ids = b
        .store
        .database()
        .search_capture_ids(LOCAL_SOURCE_ID, "synctag", 16)
        .await
        .unwrap();
    assert!(
        ids.iter().any(|id| id == capture_id.as_str()),
        "the synced tag is searchable on B immediately"
    );
    let ids = b
        .store
        .database()
        .search_capture_ids(LOCAL_SOURCE_ID, "nebula", 16)
        .await
        .unwrap();
    assert!(
        ids.iter().any(|id| id == capture_id.as_str()),
        "the synced transcript is searchable on B immediately"
    );
}

fn sample_task(id: &EntityId) -> Task {
    Task {
        id: id.clone(),
        source_id: LOCAL_SOURCE_ID.to_owned(),
        title: "Buy milk".to_owned(),
        due_at: None,
        due_label: "tomorrow".to_owned(),
        status: TaskStatus::Upcoming,
        capture_id: None,
        stamp: SyncStamp::legacy(),
    }
}

fn sample_space_event(id: &EntityId) -> SpaceEvent {
    SpaceEvent {
        id: id.clone(),
        source_id: LOCAL_SOURCE_ID.to_owned(),
        title: "Standup".to_owned(),
        time_label: "09:00".to_owned(),
        location: "Room A".to_owned(),
        stamp: SyncStamp::legacy(),
    }
}

fn sample_collection(id: &EntityId) -> Collection {
    Collection {
        id: id.clone(),
        source_id: LOCAL_SOURCE_ID.to_owned(),
        name: "Work trips".to_owned(),
        kind: CollectionKind::Manual,
        rule: None,
        stamp: SyncStamp::legacy(),
    }
}

/// Non-capture events are rejected BEFORE any transaction, stamp, or log
/// write when the sealed payload is malformed: a foreign vault (payload
/// fails to open) or a header/payload id mismatch. The rejected event id
/// never lands in `sync_events`, `META_LAST_HLC` never advances, and a
/// later genuine event with the same event id still applies cleanly.
#[tokio::test]
async fn stale_non_capture_events_are_rejected_before_tx_and_log() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let other_vault = crate::services::core::crypto::VaultKey::generate();
    let (_a, b) = pair_of(&vault).await;

    for kind in ["task", "space-event", "collection"] {
        let seal = |id: &EntityId| match kind {
            "task" => SyncEvent::task_upsert(&vault, &sample_task(id)).unwrap(),
            "space-event" => {
                SyncEvent::space_event_upsert(&vault, &sample_space_event(id)).unwrap()
            }
            _ => SyncEvent::collection_upsert(&vault, &sample_collection(id)).unwrap(),
        };
        // Two independent genuine events so the two malformed variants below
        // never share an event id with an already-logged row.
        let genuine_wrong_vault = seal(&EntityId::new());
        let genuine_id_mismatch = seal(&EntityId::new());
        let wrong_vault_event_id = genuine_wrong_vault.event_id.as_str().to_owned();
        let id_mismatch_event_id = genuine_id_mismatch.event_id.as_str().to_owned();

        // Malformed variant 1: same event id, payload sealed under a foreign
        // vault (opens as garbage -> rejected).
        let wrong_vault = genuine_wrong_vault.reseal(&vault, &other_vault).unwrap();
        // Malformed variant 2: same event id + vault, but the header entity
        // id points elsewhere (payload/header mismatch -> rejected).
        let mut id_mismatch = genuine_id_mismatch.clone();
        id_mismatch.entity_id = EntityId::new().as_str().to_owned();

        for (malformed, genuine, malformed_event_id) in [
            (wrong_vault, &genuine_wrong_vault, wrong_vault_event_id),
            (id_mismatch, &genuine_id_mismatch, id_mismatch_event_id),
        ] {
            let meta_before = b
                .store
                .database()
                .get_vault_meta(META_LAST_HLC)
                .await
                .unwrap();
            let outcome = b
                .service
                .apply_peer_batch(std::slice::from_ref(&malformed))
                .await
                .unwrap();
            assert_eq!(outcome.rejected, 1, "{kind}: malformed event rejected");
            assert_eq!(outcome.applied, 0, "{kind}: nothing applied");
            assert_eq!(outcome.stale, 0, "{kind}: never counted as stale");
            assert_eq!(outcome.failures[0].event_id, malformed_event_id);
            let logged = b
                .store
                .database()
                .list_all_sync_events()
                .await
                .unwrap()
                .into_iter()
                .any(|row| row.event_id == malformed_event_id);
            assert!(
                !logged,
                "{kind}: rejected event id must not enter sync_events"
            );
            assert_eq!(
                b.store
                    .database()
                    .get_vault_meta(META_LAST_HLC)
                    .await
                    .unwrap(),
                meta_before,
                "{kind}: rejected event must not advance META_LAST_HLC"
            );
            // The genuine event with the same id still applies cleanly.
            let outcome = b
                .service
                .apply_peer_batch(std::slice::from_ref(genuine))
                .await
                .unwrap();
            assert_eq!(
                outcome.applied, 1,
                "{kind}: genuine event with the same id applies cleanly"
            );
        }
    }
}

/// A header stamp (user or AI group) more than 24h ahead of this device's
/// wall clock is rejected with "hlc too far in future" before any DB
/// read/write, payload open, or clock observation — the log and
/// `META_LAST_HLC` stay untouched, and a genuine event still applies.
#[tokio::test]
async fn far_future_hlc_is_rejected_before_any_write() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let (_a, b) = pair_of(&vault).await;
    let now = current_wall_ms();
    let capture_id = EntityId::new();
    let event =
        SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body")).unwrap();

    for wall in [now + 48 * 60 * 60 * 1000, u64::MAX] {
        let mut skewed = event.clone();
        skewed.hlc = Hlc::new(wall, 0);
        skewed.ai_hlc = Some(Hlc::new(wall, 0));
        let meta_before = b
            .store
            .database()
            .get_vault_meta(META_LAST_HLC)
            .await
            .unwrap();
        let events_before = b.store.database().count_sync_events().await.unwrap();
        let outcome = b
            .service
            .apply_peer_batch(std::slice::from_ref(&skewed))
            .await
            .unwrap();
        assert_eq!(outcome.rejected, 1, "far-future HLC (wall {wall}) rejected");
        assert_eq!(outcome.applied, 0);
        assert_eq!(outcome.stale, 0);
        assert_eq!(outcome.failures[0].reason, "hlc too far in future");
        assert_eq!(outcome.failures[0].event_id, skewed.event_id.as_str());
        assert_eq!(
            b.store.database().count_sync_events().await.unwrap(),
            events_before,
            "sync_events untouched by the rejection"
        );
        assert_eq!(
            b.store
                .database()
                .get_vault_meta(META_LAST_HLC)
                .await
                .unwrap(),
            meta_before,
            "META_LAST_HLC untouched by the rejection"
        );
    }

    // The rejection poisons nothing: the genuine event still applies.
    let outcome = b
        .service
        .apply_peer_batch(std::slice::from_ref(&event))
        .await
        .unwrap();
    assert_eq!(outcome.applied, 1);
}

/// [`validate_remote_hlc_at`] boundary: exactly `now +
/// MAX_REMOTE_HLC_DRIFT_MS` is accepted (both stamp groups); one
/// millisecond past is rejected. A receiver clock near `u64::MAX` keeps
/// the saturating limit from wrapping backwards.
#[test]
fn validate_remote_hlc_boundary_accepts_the_bound_and_rejects_one_past() {
    let vault = crate::services::core::crypto::VaultKey::generate();
    let event = SyncEvent::task_upsert(&vault, &sample_task(&EntityId::new())).unwrap();
    let now = current_wall_ms();

    let mut at_bound = event.clone();
    at_bound.hlc = Hlc::new(now + MAX_REMOTE_HLC_DRIFT_MS, 0);
    assert!(validate_remote_hlc_at(&at_bound, now).is_ok());
    at_bound.ai_hlc = Some(Hlc::new(now + MAX_REMOTE_HLC_DRIFT_MS, 0));
    assert!(validate_remote_hlc_at(&at_bound, now).is_ok());

    let mut over = at_bound.clone();
    over.hlc = Hlc::new(now + MAX_REMOTE_HLC_DRIFT_MS + 1, 0);
    assert_eq!(
        validate_remote_hlc_at(&over, now),
        Err("hlc too far in future".to_owned())
    );
    let mut over_ai = at_bound.clone();
    over_ai.ai_hlc = Some(Hlc::new(now + MAX_REMOTE_HLC_DRIFT_MS + 1, 0));
    assert_eq!(
        validate_remote_hlc_at(&over_ai, now),
        Err("hlc too far in future".to_owned())
    );

    assert!(
        validate_remote_hlc_at(&event, u64::MAX).is_ok(),
        "saturating limit never wraps the bound backwards"
    );
}
