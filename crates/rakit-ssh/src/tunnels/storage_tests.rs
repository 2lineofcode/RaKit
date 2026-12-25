use super::*;

fn profile() -> (tempfile::TempDir, DataDir) {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
    (home, data)
}

fn ids(data: &DataDir) -> Vec<i64> {
    list(data).unwrap().iter().map(|row| row.id).collect()
}

fn add_host(data: &DataDir) {
    layout::open(data)
        .unwrap()
        .execute(
            "INSERT INTO ssh_hosts(id,label,address) VALUES(7,'Existing','fixture.invalid')",
            [],
        )
        .unwrap();
}

fn new_tunnel() -> Tunnel {
    Tunnel {
        id: 0,
        host_id: 7,
        label: "DB".into(),
        local_port: 15432,
        remote_host: "localhost".into(),
        remote_port: 5432,
    }
}

#[test]
fn tunnel_order_reopen_validation_and_atomic_writes() {
    let (_home, data) = profile();
    add_host(&data);
    let first = save(&data, new_tunnel()).unwrap();
    let second = save(
        &data,
        Tunnel {
            label: "A".into(),
            local_port: 15433,
            ..new_tunnel()
        },
    )
    .unwrap();
    let (a, b) = (first.id, second.id);
    for invalid in [vec![], vec![a], vec![a, a], vec![a, 999], vec![a; 101]] {
        assert!(reorder(&data, &invalid).is_err());
        assert_eq!(ids(&data), [a, b]);
    }
    layout::open(&data)
        .unwrap()
        .execute_batch(&format!("CREATE TRIGGER fail_tunnel_order BEFORE UPDATE OF sort_order ON ssh_tunnels WHEN NEW.id={a} BEGIN SELECT RAISE(ABORT,'fixture'); END;"))
        .unwrap();
    assert!(reorder(&data, &[b, a]).is_err());
    assert_eq!(ids(&data), [a, b]);
    layout::open(&data)
        .unwrap()
        .execute_batch("DROP TRIGGER fail_tunnel_order")
        .unwrap();
    reorder(&data, &[b, a]).unwrap();
    assert_eq!(ids(&data), [b, a]);
    save(
        &data,
        Tunnel {
            label: "Edited".into(),
            ..first.clone()
        },
    )
    .unwrap();
    assert_eq!(ids(&data), [b, a]);
    assert_eq!(get(&data, a).unwrap().label, "Edited");
    let added = save(
        &data,
        Tunnel {
            label: "AAA".into(),
            local_port: 15434,
            ..new_tunnel()
        },
    )
    .unwrap();
    assert_eq!(ids(&data), [b, a, added.id]);
    remove(&data, a).unwrap();
    assert!(remove(&data, a).is_err());
    assert!(reorder(&data, &[b, a, added.id]).is_err());
    assert_eq!(ids(&data), [b, added.id]);
}

#[test]
fn tunnels_cap_definitions_without_pruning_and_protect_their_host() {
    let (_home, data) = profile();
    add_host(&data);
    assert!(list(&data).unwrap().is_empty());
    assert!(
        save(
            &data,
            Tunnel {
                host_id: 999,
                ..new_tunnel()
            }
        )
        .is_err()
    );
    assert!(
        save(
            &data,
            Tunnel {
                id: 999,
                ..new_tunnel()
            }
        )
        .is_err()
    );
    layout::open(&data)
        .unwrap()
        .execute_batch("WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM numbers WHERE n<100) INSERT INTO ssh_tunnels(host_id,label,local_port,remote_host,remote_port) SELECT 7,'Tunnel',20000+n,'localhost',80 FROM numbers")
        .unwrap();
    assert!(save(&data, new_tunnel()).is_err());
    assert_eq!(list(&data).unwrap().len(), 100);
    let host_removal = layout::open(&data)
        .unwrap()
        .execute("DELETE FROM ssh_hosts WHERE id=7", []);
    assert!(host_removal.is_err());
}
