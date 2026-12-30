use super::{credentials::NATIVE, *};
use crate::{DataDir, layout};
use zeroize::Zeroizing;

#[derive(Default)]
struct Memory {
    values: std::cell::RefCell<std::collections::HashMap<String, Zeroizing<Vec<u8>>>>,
    reject_writes: std::cell::Cell<bool>,
}

impl Credentials for Memory {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, &'static str> {
        Ok(self.values.borrow().get(account).cloned())
    }

    fn set(&self, account: &str, value: &[u8]) -> Result<(), &'static str> {
        if self.reject_writes.get() {
            return Err("Fixture credential store is unavailable.");
        }
        self.values
            .borrow_mut()
            .insert(account.into(), Zeroizing::new(value.to_vec()));
        Ok(())
    }

    fn remove(&self, account: &str) -> Result<(), &'static str> {
        self.values.borrow_mut().remove(account);
        Ok(())
    }
}

#[test]
fn offers_typed_targets_the_vault_does_not_hold() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    let target = Target::parse("ops@Jump.test", "", "").unwrap();
    assert_eq!(target.name(), "ops@jump.test");
    assert_eq!(
        Target::parse("jump.test", "ops", "22").unwrap().port,
        Some(22)
    );
    for (destination, login, port) in [
        ("ssh://ops@jump.test", "", ""),
        ("a@jump.test", "b", ""),
        ("@jump.test", "", ""),
        ("jump.test", "", "0"),
        ("::1", "", ""),
    ] {
        assert!(Target::parse(destination, login, port).is_none());
    }
    assert!(offer(&data, &target, false).is_some());
    let host = Host {
        address: "jump.test".into(),
        username: "ops".into(),
        port: Some(22),
        ..Host::default()
    };
    save(&data, host, b"", false, &Memory::default()).unwrap();
    assert!(offer(&data, &target, false).is_none());
    // The saved host has no password yet, so a typed one is worth keeping.
    assert_eq!(offer(&data, &target, true).unwrap().address, "jump.test");
    let other = Target::parse("ops@jump.test", "", "2222").unwrap();
    assert!(offer(&data, &other, false).is_some());
    ignore(&data, &other).unwrap();
    assert!(offer(&data, &other, false).is_none());
}

#[test]
fn a_saved_password_needs_the_same_user_host_and_port() {
    let host = Host {
        address: "jump.test".into(),
        username: "ops".into(),
        credential_ref: Some(format!("{NATIVE}{}", "a".repeat(32))),
        ..Host::default()
    };
    let hosts = [host];
    let found = |destination, port, resolved| {
        Target::parse(destination, "", port)
            .unwrap()
            .password_host(&hosts, resolved)
            .is_some()
    };
    assert!(found("ops@Jump.test", "", 22));
    assert!(found("ops@jump.test", "", 2200));
    assert!(!found("jump.test", "", 22));
    assert!(!found("root@jump.test", "", 22));
    assert!(!found("ops@other.test", "", 22));
    assert!(!found("ops@jump.test", "2222", 2222));
}

#[test]
fn native_password_is_bound_to_profile_and_endpoint() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    let other = DataDir::new(home.path(), Some(&home.path().join("other"))).unwrap();
    let credentials = Memory::default();
    let host = Host {
        address: "jump.test".into(),
        username: "ops".into(),
        ..Host::default()
    };
    let mut host = save(&data, host, b"fixture", false, &credentials)
        .unwrap()
        .remove(0);
    assert_eq!(
        host.password(&data, &credentials).unwrap().as_slice(),
        b"fixture"
    );
    assert!(host.password(&other, &credentials).is_none());
    host.port = Some(2222);
    assert!(host.password(&data, &credentials).is_none());
    assert!(save(&data, host.clone(), b"", false, &credentials).is_err());
    credentials.reject_writes.set(true);
    assert!(save(&data, host.clone(), b"next", false, &credentials).is_err());
    let old = super::host(&data, host.id).unwrap();
    assert_eq!(old.port, None);
    assert_eq!(
        old.password(&data, &credentials).unwrap().as_slice(),
        b"fixture"
    );
    credentials.reject_writes.set(false);
    let host = save(&data, host, b"next", false, &credentials)
        .unwrap()
        .remove(0);
    assert_eq!(
        host.password(&data, &credentials).unwrap().as_slice(),
        b"next"
    );
    assert_eq!(credentials.values.borrow().len(), 1);
    remove(&data, host.id, &credentials).unwrap();
    assert!(credentials.values.borrow().is_empty());
}

#[test]
fn failed_password_commit_preserves_old_item_and_cleans_up_new_item() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    let credentials = Memory::default();
    let draft = Host {
        address: "jump.test".into(),
        username: "ops".into(),
        ..Host::default()
    };
    let saved = save(&data, draft, b"before", false, &credentials)
        .unwrap()
        .remove(0);
    layout::open(&data)
        .unwrap()
        .execute_batch(
            "CREATE TABLE fixture_parent (id INTEGER PRIMARY KEY);
             CREATE TABLE fixture_child (
               id INTEGER REFERENCES fixture_parent(id) DEFERRABLE INITIALLY DEFERRED
             );
             CREATE TRIGGER fail_credential_commit AFTER UPDATE OF credential_ref ON ssh_hosts
             BEGIN INSERT INTO fixture_child VALUES (1); END;",
        )
        .unwrap();

    assert!(save(&data, saved.clone(), b"after", false, &credentials).is_err());
    let reopened = host(&data, saved.id).unwrap();
    assert_eq!(reopened.credential_ref, saved.credential_ref);
    assert_eq!(
        reopened.password(&data, &credentials).unwrap().as_slice(),
        b"before"
    );
    assert_eq!(credentials.values.borrow().len(), 1);
}

#[test]
fn alias_import_is_atomic_and_idempotent() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    assert!(import_aliases(&data, &["db".into(), "-bad".into()]).is_err());
    let hosts = import_aliases(&data, &["web".into(), "WEB".into()]).unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].address, "web");
    assert!(hosts[0].credential_ref.is_none());
    assert_eq!(import_aliases(&data, &["web".into()]).unwrap().len(), 1);
}

#[test]
fn host_order_is_atomic_and_edit_keeps_position() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    let credentials = Memory::default();
    let make = |address: &str| {
        save(
            &data,
            Host {
                address: address.into(),
                ..Host::default()
            },
            b"",
            false,
            &credentials,
        )
        .unwrap()
    };
    let first = make("one.test")[0].id;
    let second = make("two.test")[1].id;
    let connection = layout::open(&data).unwrap();
    connection
        .execute_batch(&format!(
            "CREATE TRIGGER fail_host_order BEFORE UPDATE OF sort_order ON ssh_hosts
             WHEN NEW.id = {first} BEGIN SELECT RAISE(ABORT, 'fixture'); END;"
        ))
        .unwrap();
    assert!(place_host(&data, second, first).is_err());
    assert_eq!(
        hosts(&data)
            .unwrap()
            .iter()
            .map(|host| host.id)
            .collect::<Vec<_>>(),
        [first, second]
    );

    connection
        .execute_batch("DROP TRIGGER fail_host_order")
        .unwrap();
    let mut moved = place_host(&data, second, first).unwrap().remove(0);
    assert_eq!(moved.id, second);
    moved.label = "Renamed".into();
    assert_eq!(
        save(&data, moved, b"", false, &credentials).unwrap()[0].id,
        second
    );
    assert_eq!(make("three.test")[2].address, "three.test");
}

#[test]
fn existing_hosts_round_trip_in_saved_order() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    assert!(hosts(&data).unwrap().is_empty());
    let storage = layout::open(&data).unwrap();
    storage
        .execute_batch(
            "INSERT INTO ssh_hosts (label, address, username, port, credential_ref, sort_order)
             VALUES ('First insert', 'example.test', '', NULL, NULL, 2),
                    ('First shown', 'jump.test', 'ops', 2222, 'fixture-ref', 1)",
        )
        .unwrap();
    let list = hosts(&data).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].label, "First shown");
    assert_eq!(list[0].port, Some(2222));
    assert_eq!(list[1].port, None);

    let credentials = Memory::default();
    let mut renamed = list[0].clone();
    renamed.label = "Renamed".into();
    save(&data, renamed, b"", false, &credentials).unwrap();
    drop(storage);

    let reopened = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    let saved = hosts(&reopened).unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].id, list[0].id);
    assert_eq!(saved[0].label, "Renamed");
    assert_eq!(saved[0].address, "jump.test");
    assert_eq!(saved[0].username, "ops");
    assert_eq!(saved[0].port, Some(2222));
    assert_eq!(saved[0].credential_ref.as_deref(), Some("fixture-ref"));
    assert_eq!(saved[1].id, list[1].id);
    assert_eq!(saved[1].port, None);
    assert!(saved[1].username.is_empty() && saved[1].credential_ref.is_none());
    assert!(credentials.values.borrow().is_empty());
}

#[test]
fn vault_updates_order_without_rewriting_legacy_credentials() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    let mut profile = Host {
        id: 0,
        label: String::new(),
        address: "one.test".into(),
        username: "ops".into(),
        port: None,
        credential_ref: None,
    };
    let credentials = Memory::default();
    let first = save(&data, profile.clone(), b"", false, &credentials)
        .unwrap()
        .remove(0);
    profile.address = "two.test".into();
    let second = save(&data, profile, b"", false, &credentials)
        .unwrap()
        .remove(1);
    assert_eq!(move_host(&data, second.id, false).unwrap()[0].id, second.id);

    let storage = layout::open(&data).unwrap();
    storage
        .execute(
            "UPDATE ssh_hosts SET credential_ref = 'legacy' WHERE id = ?1",
            [second.id],
        )
        .unwrap();
    let mut profile = host(&data, second.id).unwrap();
    profile.address = "different.test".into();
    assert!(save(&data, profile, b"", false, &credentials).is_err());
    assert!(remove(&data, second.id, &credentials).is_err());
    assert_eq!(
        remove(&data, first.id, &credentials).unwrap()[0].address,
        "two.test"
    );
}

#[test]
fn save_normalizes_the_target_and_rejects_invalid_password_actions() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    let credentials = Memory::default();
    let draft = Host {
        label: " ".into(),
        address: " jump.test ".into(),
        username: " ops ".into(),
        ..Host::default()
    };
    assert!(save(&data, draft.clone(), b"fixture", true, &credentials).is_err());
    assert!(save(&data, draft.clone(), b"bad\n", false, &credentials).is_err());
    assert!(hosts(&data).unwrap().is_empty());
    assert!(credentials.values.borrow().is_empty());
    let saved = save(&data, draft, b"", false, &credentials)
        .unwrap()
        .remove(0);
    assert_eq!(saved.label, "jump.test");
    assert_eq!(saved.address, "jump.test");
    assert_eq!(saved.username, "ops");
}
