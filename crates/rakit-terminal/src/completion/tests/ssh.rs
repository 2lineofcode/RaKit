// Ported from RaKit `completion/ssh/tests.rs`.
use super::*;
#[test]
fn suggestions_use_aliases_known_host_fields_and_saved_metadata_without_keys_or_execution() {
    let fixture = tempfile::tempdir().unwrap();
    let ssh = fixture.path().join(".ssh");
    std::fs::create_dir(&ssh).unwrap();
    std::fs::write(ssh.join("config"), "Host prod example.test\nHost *.wild !excluded\nInclude extra\nProxyCommand touch sentinel\nMatch exec \"touch sentinel\"\n").unwrap();
    std::fs::write(
        ssh.join("extra"),
        "Host=\"included\" # note\nInclude config\n",
    )
    .unwrap();
    std::fs::write(ssh.join("known_hosts"), "10.0.0.1,known.test ssh-ed25519 AAAAKEY\n[other.test]:2222 ssh-rsa AAAAKEY\n|1|HASH|HASH ssh-ed25519 AAAAKEY\n@revoked revoked.test ssh-rsa AAAAKEY\n").unwrap();
    let home = fixture.path().to_str().unwrap();
    let values = complete(home, "", vec![])
        .into_iter()
        .map(|item| item.value)
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        [
            "10.0.0.1",
            "example.test",
            "included",
            "known.test",
            "other.test",
            "prod"
        ]
    );
    assert_eq!(complete(home, "bob@pro", vec![])[0].value, "bob@prod");
    assert_eq!(complete(home, "bob@rod", vec![])[0].value, "bob@prod");
    assert_eq!(complete(home, "OTHER", vec![])[0].value, "other.test");
    assert_eq!(complete(home, "bob@prd", vec![])[0].value, "bob@prod");
    assert!(complete(home, "[", vec![]).is_empty());
    std::fs::write(
        ssh.join("known_hosts"),
        "100.113.201.87 ssh-ed25519 KEY\n201.example.test ssh-ed25519 KEY\n",
    )
    .unwrap();
    let partial = complete(home, "201", vec![]);
    assert_eq!(
        partial
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        ["201.example.test", "100.113.201.87"]
    );
    assert_eq!(
        complete(home, "alice@201", vec![])[1].value,
        "alice@100.113.201.87"
    );
    assert!(complete(home, "missing", vec![]).is_empty());
    let saved = SavedHost {
        label: "Production".into(),
        address: "prod".into(),
        username: "bob".into(),
    };
    let choices = complete(home, "alice@pro", vec![saved]);
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].value, "alice@prod");
    assert_eq!(choices[0].label, "Production");
    assert!(!fixture.path().join("sentinel").exists());
    assert_eq!(words("Host = \"quoted\" # comment"), ["Host", "quoted"]);
    for file in ["config", "extra", "known_hosts"] {
        std::fs::remove_file(ssh.join(file)).unwrap();
    }
    std::fs::remove_dir(ssh).unwrap();
}
