//! Sibling-gated cross-repo parity test (ADR-0110 §5 invariant 6 /
//! `DESKTOP_HANDOFF.md` D12): runs the shared ESSAKEY1 golden vectors the
//! mobile repo maintains in `crates/essencia-core/src/vault_envelope.rs`
//! through `essencia_core::vault_envelope`, proving byte-identical
//! desktop/mobile recovery-envelope parity.
//!
//! The vectors are committed constants (fixed passphrase, device id,
//! timestamp, salt, nonce, and 32-byte vault key) — both repos seal and open
//! byte-identical `.essencia-key` files. Only the open path is public in the
//! core (`seal_with` is test-only there), so the parity assertion here is
//! that opening the committed envelope yields the fixed key, device id, and
//! timestamp. A drift guard fails when the sibling checkout moves the vectors
//! and this mirror has not been updated; when the sibling checkout is absent
//! the drift guard skips cleanly, mirroring `sync_vectors.rs`.

use essencia_core::crypto::KEY_LEN;
use essencia_core::vault_envelope::{VaultEnvelopeError, open_vault_recovery};

const MOBILE_SOURCE_REL: &str = "../essencia-mobile/crates/essencia-core/src/vault_envelope.rs";

/// Fixed test constants mirrored verbatim from the mobile repo's golden
/// vectors. Never use these values anywhere else — they exist so mobile and
/// desktop open byte-identical recovery files (ADR-0110 §5 invariant 6).
const GOLDEN_PASSPHRASE: &str = "correct horse battery staple";
const GOLDEN_DEVICE_ID: &str = "1111111111111111";
const GOLDEN_CREATED_AT: &str = "2026-12-28T00:00:00Z";
const GOLDEN_VAULT_KEY_BYTES: [u8; KEY_LEN] = [7u8; KEY_LEN];

/// Sealed by the mobile build from the constants above and committed for
/// desktop parity (`vault_envelope.rs` `GOLDEN_ENVELOPE`).
const GOLDEN_ENVELOPE: &str = r#"{"format":"ESSAKEY1","kdf":{"alg":"argon2id","memory_kib":65536,"iterations":3,"parallelism":1,"salt_b64":"AwMDAwMDAwMDAwMDAwMDAw"},"cipher":{"alg":"xchacha20poly1305","nonce_b64":"BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"},"ciphertext_b64":"kkrqD0EJILNAlaoCaMGqeaaMgtL3AYZSHweqw9JwOqOXeyO7ZqdOjfWZY9RSzFhmjcm8VrZZS7X6vh--429MApQkMVEsRR126BmLoCOhJRE3OPocime7AiZNd54XqnCzFt9l6GCFaRjvbv8sVdTi7dg1zF3sax2HL0BfYPJpgeppks0eqn5KNxNeAeOnUiH1bZg"}"#;

/// The mobile source that owns the vectors, or `None` when the sibling
/// checkout is absent (clean skip, not a failure — same rule as
/// `sync_vectors.rs`).
fn mobile_source() -> Option<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(MOBILE_SOURCE_REL);
    std::fs::read_to_string(path).ok()
}

#[test]
fn golden_envelope_opens_to_the_fixed_key_device_and_timestamp() {
    let recovered = open_vault_recovery(GOLDEN_ENVELOPE, GOLDEN_PASSPHRASE)
        .expect("the shared ESSAKEY1 golden envelope must open through essencia-core");
    assert_eq!(
        recovered.vault_key.as_bytes(),
        &GOLDEN_VAULT_KEY_BYTES,
        "desktop must recover the golden vault key byte-identically"
    );
    assert_eq!(recovered.device_id.as_str(), GOLDEN_DEVICE_ID);
    assert_eq!(recovered.created_at, GOLDEN_CREATED_AT);
}

#[test]
fn mirrored_golden_constants_still_match_the_mobile_source() {
    // Drift guard: with the sibling checkout present, the vectors mirrored
    // above must still appear verbatim in the mobile source. A changed
    // vector fails here until the desktop mirror is updated in lockstep
    // (AGENTS.md rule 11). Absent sibling: clean skip.
    let Some(source) = mobile_source() else {
        eprintln!(
            "skipping vector drift guard: sibling mobile checkout not found at {MOBILE_SOURCE_REL}"
        );
        return;
    };
    for needle in [
        format!("const GOLDEN_PASSPHRASE: &str = \"{GOLDEN_PASSPHRASE}\";"),
        format!("const GOLDEN_DEVICE_ID: &str = \"{GOLDEN_DEVICE_ID}\";"),
        format!("const GOLDEN_CREATED_AT: &str = \"{GOLDEN_CREATED_AT}\";"),
        GOLDEN_ENVELOPE.to_owned(),
    ] {
        assert!(
            source.contains(&needle),
            "mobile golden vector drifted — mirror the update into this test: {needle}"
        );
    }
}

#[test]
fn wrong_passphrase_and_malformed_files_share_one_error() {
    // No oracle (ADR-0110 §3.4): a wrong passphrase and a corrupt file are
    // indistinguishable through the shared core.
    let wrong = open_vault_recovery(GOLDEN_ENVELOPE, "Tr0ub4dor&3-night");
    let malformed = open_vault_recovery("not json", GOLDEN_PASSPHRASE);
    assert_eq!(wrong.err(), Some(VaultEnvelopeError::Invalid));
    assert_eq!(malformed.err(), Some(VaultEnvelopeError::Invalid));
}
