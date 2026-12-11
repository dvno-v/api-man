//! Run separately against an unlocked, disposable platform credential store.
use apiman_core::{Environment, KeyValue, store};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

#[test]
#[ignore = "requires an unlocked native credential service"]
fn native_credential_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    store::init_collection(root, "Vault test").unwrap();
    let mut env = Environment {
        name: "Test".into(),
        file_path: store::new_environment_path(root, "Test"),
        values: vec![KeyValue::new("token", "dummy-value".repeat(1024)).secret()],
        local: false,
    };
    store::save_environment(&env).unwrap();
    let file = root.join("environments").canonicalize().unwrap().join("test.local.yaml");
    let account = URL_SAFE_NO_PAD.encode(Sha256::digest(file.as_os_str().as_encoded_bytes()));
    let entry = keyring::v1::Entry::new("api-man", &account).unwrap();
    assert_eq!(entry.get_secret().unwrap().len(), 32);
    assert_eq!(store::load_workspace(root).unwrap().1, [env.clone()]);
    env.values[0].value = "dummy-rotation".into();
    store::save_environment(&env).unwrap();
    assert_eq!(store::load_workspace(root).unwrap().1, [env.clone()]);
    for path in [&file, &env.file_path] {
        assert!(!std::fs::read_to_string(path).unwrap().contains("dummy-"));
    }
    entry.delete_credential().unwrap();
    assert!(store::load_workspace(root).is_err());
    assert!(store::save_environment(&env).is_err());
}
