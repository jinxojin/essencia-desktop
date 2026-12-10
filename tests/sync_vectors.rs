//! Sibling-gated cross-repo parity test (ADR-0008): exercises the pure
//! `essencia-core` dependency against the shared golden fixture maintained by
//! the mobile repo (`crates/essencia-core/tests/fixtures/sync-vectors-v1.json`,
//! regenerated there via `cargo run -p essencia-core --example gen_sync_vectors`).
//!
//! Covers: the pairing QR payload + fingerprint, the four sealed entity
//! envelopes (Capture/Task/SpaceEvent/Collection), and the negative crypto
//! cases (wrong key, tampered nonce, wrong AAD). The fixture is read at
//! runtime so the test skips cleanly when the sibling checkout is absent;
//! when it is present every case must assert (0 skipped).

use essencia_core::crypto::VaultKey;
use essencia_core::domain::{Capture, Collection, SpaceEvent, Task};
use essencia_core::pairing::PairingPayload;
use essencia_core::sync::SyncEvent;
use serde_json::Value;

const FIXTURE_REL: &str =
    "../essencia-mobile/crates/essencia-core/tests/fixtures/sync-vectors-v1.json";

/// Load the golden fixture, or `None` when the sibling repo is not checked
/// out next to this workspace (clean skip, not a failure).
fn fixture() -> Option<Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_REL);
    match std::fs::read_to_string(&path) {
        Ok(raw) => Some(serde_json::from_str(&raw).expect("golden fixture parses")),
        Err(_) => {
            eprintln!("skipping sync-vector parity: sibling fixture not found at {FIXTURE_REL}");
            None
        }
    }
}

#[test]
fn pairing_vector_matches_fixed_qr_and_fingerprint() {
    let Some(fx) = fixture() else { return };
    assert_eq!(
        fx["version"].as_u64(),
        Some(1),
        "fixture is sync-vectors-v1"
    );
    let pairing = &fx["pairing"];
    let decoded = PairingPayload::decode(pairing["ess1"].as_str().unwrap()).unwrap();
    assert_eq!(
        decoded.fingerprint(),
        pairing["expected_fingerprint"].as_str().unwrap(),
        "QR fingerprint must match the shared vector"
    );
    assert_eq!(
        decoded.device_id.to_string(),
        pairing["device_id"].as_str().unwrap()
    );
    assert_eq!(decoded.label, pairing["label"].as_str().unwrap());
    assert_eq!(
        decoded.x25519_public,
        pairing["x25519_public_b64"].as_str().unwrap()
    );
    assert_eq!(
        decoded.vault_key,
        pairing["vault_key_b64"].as_str().unwrap()
    );
    assert_eq!(decoded.node_id.as_deref(), pairing["node_id"].as_str());
}

#[test]
fn sealed_vectors_open_exactly_and_tampering_fails() {
    let Some(fx) = fixture() else { return };
    let sealed = fx["sealed"].as_array().unwrap();
    assert!(sealed.len() >= 7, "fixture keeps its sealed cases");

    // Every required case is exercised — 0 skipped when the fixture exists.
    let names: Vec<&str> = sealed.iter().map(|c| c["name"].as_str().unwrap()).collect();
    for required in [
        "capture",
        "task",
        "space_event",
        "collection",
        "tamper_wrong_key",
        "tamper_nonce",
        "tamper_wrong_aad",
    ] {
        assert!(
            names.contains(&required),
            "fixture is missing case: {required}"
        );
    }

    for case in sealed {
        let name = case["name"].as_str().unwrap();
        let vault = VaultKey::from_base64(case["vault_key_b64"].as_str().unwrap()).unwrap();
        let event: SyncEvent = serde_json::from_value(case["event"].clone()).unwrap();
        let expect_error = case["expect_error"].as_bool().unwrap();

        let opened: Result<Value, _> = match case["entity"].as_str().unwrap() {
            "capture" => event
                .open::<Capture>(&vault)
                .map(|v| serde_json::to_value(v).unwrap()),
            "task" => event
                .open::<Task>(&vault)
                .map(|v| serde_json::to_value(v).unwrap()),
            "space_event" => event
                .open::<SpaceEvent>(&vault)
                .map(|v| serde_json::to_value(v).unwrap()),
            "collection" => event
                .open::<Collection>(&vault)
                .map(|v| serde_json::to_value(v).unwrap()),
            other => panic!("unknown entity kind in fixture: {other}"),
        };

        if expect_error {
            assert!(
                opened.is_err(),
                "{name}: tampered/wrong-key envelope must fail"
            );
        } else {
            let opened = opened.unwrap_or_else(|_| panic!("{name}: valid envelope must open"));
            assert_eq!(
                opened, case["expected"],
                "{name}: decrypted record mismatch"
            );
        }
    }
}

#[test]
fn negative_crypto_cases_are_all_capture_envelope_tampering() {
    let Some(fx) = fixture() else { return };
    let sealed = fx["sealed"].as_array().unwrap();
    for name in ["tamper_wrong_key", "tamper_nonce", "tamper_wrong_aad"] {
        let case = sealed
            .iter()
            .find(|c| c["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("missing negative case: {name}"));
        assert_eq!(
            case["expect_error"].as_bool(),
            Some(true),
            "{name}: fixture must mark the case as expected-failure"
        );
        let vault = VaultKey::from_base64(case["vault_key_b64"].as_str().unwrap()).unwrap();
        let event: SyncEvent = serde_json::from_value(case["event"].clone()).unwrap();
        assert!(
            event.open::<Capture>(&vault).is_err(),
            "{name}: envelope must not open"
        );
    }
}
