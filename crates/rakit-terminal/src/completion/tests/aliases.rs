// Ported from RaKit `terminal/tests/aliases_tests.rs`.
use super::*;
use std::collections::HashMap;
fn words(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}
fn aliases() -> HashMap<String, String> {
    [
        ("g", "git"),
        ("gs", "g status"),
        ("ls", "ls -G"),
        ("c", "cd 'folder with space'"),
        ("last", "printf 'not run' && git"),
        ("after", "printf 'not run'; "),
        ("a", "b"),
        ("b", "a"),
        ("dynamic", "$(touch marker)"),
    ]
    .into_iter()
    .map(|(name, value)| (name.into(), value.into()))
    .collect()
}
#[test]
fn aliases_resolve_only_complete_unquoted_root_words_with_a_bounded_chain() {
    let catalog = aliases();
    for (input, raw, expected) in [
        (words(&["gs"]), "gs ", words(&["git", "status"])),
        (
            words(&["g", "status"]),
            "g status ",
            words(&["git", "status"]),
        ),
        (words(&["ls"]), "ls ", words(&["ls", "-G"])),
        (words(&["c"]), "c ", words(&["cd", "folder with space"])),
        (words(&["g"]), "'g' ", words(&["g"])),
        (words(&["g"]), "\\g ", words(&["g"])),
        (words(&["g"]), "g'it' ", words(&["g"])),
        (
            words(&["g", "status"]),
            "echo before && g status ",
            words(&["git", "status"]),
        ),
        (words(&["FOO=bar", "g"]), "FOO=bar g ", words(&["git"])),
        (words(&["FOO=bar", "g"]), "FOO='bar' g ", words(&["git"])),
        (
            words(&["g", "-c", "color=$"]),
            "g -c color=\"$\" ",
            words(&["git", "-c", "color=$"]),
        ),
        (
            words(&["FOO=bar", "g"]),
            "\"FOO=bar\" g ",
            words(&["FOO=bar", "g"]),
        ),
        (
            words(&["FOO=bar", "g"]),
            "FO\\O=bar g ",
            words(&["FOO=bar", "g"]),
        ),
        (words(&["dynamic"]), "dynamic ", words(&["dynamic"])),
        (
            words(&["last", "status"]),
            "last status ",
            words(&["git", "status"]),
        ),
        (words(&["after"]), "after ", vec![]),
    ] {
        assert_eq!(
            resolve(&input, Some(raw), &catalog),
            (expected, false),
            "{raw}"
        );
    }
    assert!(resolve(&words(&["a"]), Some("a "), &catalog).0.len() <= 1);
    assert!(resolve(&[], Some(""), &catalog).0.is_empty());
    assert_eq!(
        resolve(
            &words(&["CDPATH=elsewhere", "cd"]),
            Some("CDPATH=elsewhere cd "),
            &catalog
        ),
        (words(&["cd"]), true)
    );
    let mut catalog = catalog;
    catalog.insert("project".into(), "CDPATH=elsewhere cd".into());
    assert_eq!(
        resolve(&words(&["project"]), Some("project "), &catalog),
        (words(&["cd"]), true)
    );
}
#[test]
fn ssh_intent_follows_resolved_options_and_destination() {
    for (args, fragment, expected) in [
        (words(&["ssh"]), "server", true),
        (words(&["ssh", "-p"]), "22", false),
        (words(&["ssh", "-p", "22"]), "server", true),
        (words(&["ssh", "-p22"]), "server", true),
        (
            words(&["ssh", "-o", "ProxyCommand=literal"]),
            "server",
            true,
        ),
        (words(&["ssh", "server"]), "command", false),
        (words(&["ssh", "--"]), "-literal", true),
        (words(&["ssh"]), "-v", false),
        (words(&["other"]), "server", false),
    ] {
        assert_eq!(ssh_target(&args, fragment), expected, "{args:?}");
    }
}
