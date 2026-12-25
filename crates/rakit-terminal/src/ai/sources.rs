//! Bounded project excerpts adapted from RaKit src-tauri/src/terminal/ai_sources.rs at 3cab6227.

use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
}

#[derive(Serialize)]
pub(super) struct Excerpt {
    #[serde(flatten)]
    pub(super) source: Source,
    text: String,
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn allowed_source_path(path: &str) -> bool {
    crate::git::valid_path(path) && path.len() <= 512 && allowed_components(Path::new(path))
}

fn allowed_components(path: &Path) -> bool {
    path.components().all(|part| {
        let Some(name) = part.as_os_str().to_str() else {
            return false;
        };
        !name.starts_with('.')
            && !name.contains([':', '\\'])
            && !name.chars().any(char::is_control)
            && !words(name).any(|word| {
                [
                    "credentials",
                    "secret",
                    "secrets",
                    "password",
                    "token",
                    "keychain",
                ]
                .iter()
                .any(|sensitive| word.eq_ignore_ascii_case(sensitive))
            })
    })
}

fn supported_file(path: &str) -> bool {
    if !allowed_source_path(path) {
        return false;
    }
    let extension = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    [
        "md", "mdx", "txt", "rst", "adoc", "rs", "ts", "tsx", "js", "jsx", "py", "dart", "go",
        "swift", "java", "kt", "c", "h", "cpp", "css", "html",
    ]
    .iter()
    .any(|kind| extension.eq_ignore_ascii_case(kind))
}

pub(super) fn project_directory(cwd: &Path) -> Option<PathBuf> {
    if !cwd.is_absolute() || !allowed_components(cwd) {
        return None;
    }
    let cwd = cwd.canonicalize().ok()?;
    allowed_components(&cwd).then_some(cwd)
}

fn requested_files(question: &str) -> Vec<&str> {
    let mut paths = Vec::new();
    // shortcut: accept literal relative paths and backticked names; add file picking for other filenames.
    let candidates = question.split('`').enumerate().flat_map(|(index, part)| {
        let (plain, quoted) = if index % 2 == 0 {
            (Some(part), None)
        } else {
            (None, Some(part))
        };
        plain
            .into_iter()
            .flat_map(str::split_whitespace)
            .chain(quoted)
    });
    for candidate in candidates {
        let path = candidate
            .trim_matches(['`', '"', '\'', '(', ')', '[', ']', ',', ':', ';', '?', '!'])
            .trim_end_matches('.')
            .trim_start_matches("./");
        if supported_file(path) && !paths.contains(&path) {
            paths.push(path);
            if paths.len() == 3 {
                break;
            }
        }
    }
    paths
}

fn search_terms(question: &str) -> Vec<&str> {
    let locating_code = words(question).any(|word| {
        [
            "where",
            "dimana",
            "mana",
            "implementasi",
            "diimplementasikan",
            "implemented",
            "function",
            "fungsi",
            "component",
            "komponen",
            "handler",
            "source",
        ]
        .contains(&word)
    }) || question.contains("cara kerja")
        || question.contains("how does");
    if !locating_code {
        return Vec::new();
    }
    let ignored = [
        "where",
        "dimana",
        "mana",
        "implementasi",
        "diimplementasikan",
        "implemented",
        "function",
        "fungsi",
        "component",
        "komponen",
        "handler",
        "source",
        "cara",
        "kerja",
        "how",
        "does",
        "the",
        "this",
        "yang",
        "ini",
        "itu",
        "apa",
        "gimana",
        "bagaimana",
        "find",
        "file",
        "repo",
        "kode",
        "code",
        "fitur",
        "feature",
        "dibuat",
        "letak",
        "ada",
        "defined",
        "located",
        "coba",
        "check",
        "cek",
        "tolong",
        "jelaskan",
    ];
    let mut terms = Vec::new();
    for word in words(question).filter(|word| word.len() >= 3 && !ignored.contains(word)) {
        let term = match word {
            "saran" | "suggestion" | "suggestions" => "suggest",
            _ => word,
        };
        if !terms.contains(&term) {
            terms.push(term);
            if terms.len() == 6 {
                break;
            }
        }
    }
    terms
}

fn search_code(root: &str, terms: &[&str], stopped: &AtomicBool) -> Vec<Excerpt> {
    // shortcut: rank literal keyword hits from tracked files; add semantic retrieval when synonyms dominate.
    let mut command = crate::git::command(root);
    command.args([
        "grep",
        "-l",
        "-z",
        "-I",
        "-i",
        "-F",
        "--no-textconv",
        "--no-recurse-submodules",
    ]);
    for term in terms {
        command.args(["-e", term]);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    let Ok(output) =
        crate::process_wait::run_prepared(command, stopped, Duration::from_millis(1200))
    else {
        return Vec::new();
    };
    if !output.success || !output.stdout_valid_utf8 {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for path in output
        .stdout
        .split_terminator('\0')
        .filter(|path| {
            supported_file(path)
                && !path.split('/').any(|part| {
                    ["node_modules", "vendor", "target", "dist", "generated"].contains(&part)
                })
        })
        .take(96)
    {
        if stopped.load(Ordering::Acquire) || Instant::now() >= deadline {
            break;
        }
        let Ok(text) = crate::git::file::read(root, path, stopped) else {
            continue;
        };
        let lowercase = text.to_lowercase();
        let coverage = terms
            .iter()
            .filter(|term| lowercase.contains(**term))
            .count();
        let Some((line, focus)) = lowercase
            .lines()
            .enumerate()
            .map(|(line, text)| {
                (
                    line,
                    terms.iter().filter(|term| text.contains(**term)).count(),
                )
            })
            .filter(|(_, count)| *count > 0)
            .max_by_key(|(line, count)| (*count, std::cmp::Reverse(*line)))
        else {
            continue;
        };
        if let Some(source) = code_excerpt(path, &text, line, terms) {
            let filename = Path::new(path)
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_lowercase();
            let name_hits = terms
                .iter()
                .filter(|term| filename.contains(**term))
                .count();
            matches.push(((coverage, focus, name_hits), source));
        }
    }
    matches.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    matches
        .into_iter()
        .take(3)
        .map(|(_, source)| source)
        .collect()
}

fn code_excerpt(path: &str, text: &str, line: usize, terms: &[&str]) -> Option<Excerpt> {
    let hit = text.lines().nth(line)?;
    if hit.len() > 900 {
        let lowercase = hit.to_ascii_lowercase();
        let offset = terms
            .iter()
            .find_map(|term| lowercase.find(term))
            .unwrap_or(0);
        let start = hit.floor_char_boundary(offset.saturating_sub(300));
        return excerpt(path, std::iter::once((line, &hit[start..])), 1800);
    }
    let preceding = line.saturating_sub(4);
    let prefix_bytes: usize = text
        .lines()
        .skip(preceding)
        .take(line - preceding)
        .map(|text| text.len() + 1)
        .sum();
    let start = if prefix_bytes <= 600 { preceding } else { line };
    excerpt(path, text.lines().enumerate().skip(start).take(12), 1800)
}

pub(super) fn collect(cwd: &str, question: &str, stopped: &AtomicBool) -> Vec<Excerpt> {
    if stopped.load(Ordering::Acquire) || cwd.len() > 4096 || cwd.chars().any(char::is_control) {
        return Vec::new();
    }
    let files = requested_files(question);
    let question = question.to_lowercase();
    let terms = search_terms(&question);
    let launch = [
        ("install", &["install", "instal", "pasang"][..]),
        ("deps", &["deps", "dependencies", "dependensi", "setup"][..]),
        (
            "run",
            &["run", "start", "jalanin", "jalankan", "menjalankan"][..],
        ),
        ("build", &["build", "compile", "kompilasi"][..]),
    ]
    .into_iter()
    .find_map(|(target, terms)| {
        words(&question)
            .any(|word| terms.contains(&word))
            .then_some(target)
    });
    let about_project = words(&question).any(|word| {
        [
            "repo",
            "repository",
            "project",
            "proyek",
            "app",
            "aplikasi",
            "codebase",
            "arsitektur",
            "architecture",
            "fitur",
            "feature",
        ]
        .contains(&word)
    });
    if (files.is_empty() && terms.is_empty() && !about_project && launch.is_none())
        || stopped.load(Ordering::Acquire)
    {
        return Vec::new();
    }
    let Some(cwd) = project_directory(Path::new(cwd)) else {
        return Vec::new();
    };
    let repository = cwd.ancestors().take(16).find(|path| {
        fs::symlink_metadata(path.join(".git")).is_ok_and(|meta| meta.is_dir() || meta.is_file())
    });
    let root = repository.unwrap_or(&cwd);
    let cwd_prefix = cwd.strip_prefix(root).unwrap_or(Path::new(""));
    let Some(root) = root.to_str() else {
        return Vec::new();
    };
    let read = |path: &str| {
        (!stopped.load(Ordering::Acquire) && allowed_source_path(path))
            .then(|| crate::git::file::read(root, path, stopped).ok())
            .flatten()
    };
    let mut excerpts = Vec::new();
    if !files.is_empty() {
        let bytes_per_file = 8192 / files.len();
        for file in files {
            let relative = cwd_prefix.join(file);
            let candidates = relative.to_str().into_iter().chain(std::iter::once(file));
            if let Some((path, text)) = candidates
                .into_iter()
                .find_map(|path| read(path).map(|text| (path, text)))
                && !excerpts
                    .iter()
                    .any(|excerpt: &Excerpt| excerpt.source.path == path)
            {
                excerpts.extend(excerpt(path, text.lines().enumerate(), bytes_per_file));
            }
        }
        return excerpts;
    }
    if repository.is_some() && !terms.is_empty() {
        excerpts = search_code(root, &terms, stopped);
        if !excerpts.is_empty() {
            return excerpts;
        }
    }
    if let Some((path, text)) = ["README.md", "README", "README.rst"]
        .into_iter()
        .find_map(|path| read(path).map(|text| (path, text)))
    {
        excerpts.extend(document_excerpt(path, &text, launch));
    }
    if let Some(target) = launch {
        if let Some(text) = read("docs/development.md") {
            excerpts.extend(document_excerpt("docs/development.md", &text, launch));
        }
        // Check directory entries to preserve the spelling on case-insensitive volumes.
        let names: Vec<_> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .take(1024)
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        if let Some((path, text)) = ["GNUmakefile", "makefile", "Makefile"]
            .into_iter()
            .filter(|path| names.iter().any(|name| name == *path))
            .find_map(|path| read(path).map(|text| (path, text)))
            && let Some((line, text)) = text
                .lines()
                .enumerate()
                .find(|(_, line)| line.split_once(':').is_some_and(|(name, _)| name == target))
        {
            excerpts.extend(excerpt(path, std::iter::once((line, text)), 1800));
        }
    }
    excerpts
}

fn document_excerpt(path: &str, text: &str, target: Option<&str>) -> Option<Excerpt> {
    let start = target
        .and_then(|target| {
            text.lines()
                .position(|line| words(line).any(|word| word.eq_ignore_ascii_case(target)))
        })
        .map_or(0, |line| line.saturating_sub(2));
    excerpt(path, text.lines().enumerate().skip(start).take(22), 1800)
}

fn excerpt<'a>(
    path: &str,
    lines: impl Iterator<Item = (usize, &'a str)>,
    max_bytes: usize,
) -> Option<Excerpt> {
    let mut text = String::new();
    let mut start_line = 0;
    let mut end_line = 0;
    for (index, line) in lines {
        if start_line == 0 {
            start_line = index + 1;
        }
        let remaining = max_bytes - text.len() - 1;
        text.push_str(&line[..line.floor_char_boundary(remaining)]);
        text.push('\n');
        end_line = index + 1;
        if line.len() >= remaining {
            break;
        }
    }
    if text.trim().is_empty()
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return None;
    }
    Some(Excerpt {
        source: Source {
            path: path.to_owned(),
            start_line,
            end_line,
        },
        text,
    })
}

pub(super) fn identity(cwd: &str, stopped: &AtomicBool) -> String {
    if cwd.len() > 4096 || cwd.chars().any(char::is_control) || stopped.load(Ordering::Acquire) {
        return String::new();
    }
    let Some(path) = project_directory(Path::new(cwd)) else {
        return String::new();
    };
    let Some(cwd) = path.to_str() else {
        return String::new();
    };
    const ENTRY_POINTS: [&str; 6] = ["deps", "dev", "install", "run", "serve", "start"];
    let read = |name| {
        crate::git::file::read(cwd, name, stopped)
            .ok()
            .filter(|text| text.len() <= 64 * 1024)
    };
    let mut details = String::new();
    if let Some(makefile) = ["GNUmakefile", "makefile", "Makefile"]
        .into_iter()
        .find_map(read)
    {
        let names: Vec<_> = ENTRY_POINTS
            .into_iter()
            .filter(|name| {
                makefile.lines().any(|line| {
                    line.split_once(':')
                        .is_some_and(|(target, rule)| target == *name && !rule.starts_with('='))
                })
            })
            .collect();
        if !names.is_empty() {
            details.push_str(&format!(
                "Make targets in the active directory: {}.\n",
                names.join(", ")
            ));
        }
    }
    if let Some(package) =
        read("package.json").and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    {
        append_project_identity(&mut details, "package.json", |key| {
            package[key].as_str().map(str::to_owned)
        });
        let scripts: Vec<_> = ENTRY_POINTS
            .into_iter()
            .filter(|name| package["scripts"][*name].is_string())
            .collect();
        if !scripts.is_empty() {
            details.push_str(&format!(
                "package.json script names in the active directory: {}.\n",
                scripts.join(", ")
            ));
        }
    }
    if let Some(pubspec) = read("pubspec.yaml") {
        append_project_identity(&mut details, "pubspec.yaml", |key| {
            pubspec_field(&pubspec, key)
        });
    }
    details
}

fn append_project_identity(
    details: &mut String,
    manifest: &str,
    field: impl Fn(&str) -> Option<String>,
) {
    for key in ["name", "description"] {
        let Some(value) = field(key) else { continue };
        let value = value.trim();
        if !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control) {
            details.push_str(&format!("Project {key} ({manifest}): {value:?}\n"));
        }
    }
}

fn pubspec_field(text: &str, key: &str) -> Option<String> {
    // shortcut: support simple top-level single-line scalars; use a YAML parser if multiline metadata is needed.
    let value = text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name == key).then(|| value.trim())
    })?;
    match value.chars().next()? {
        '"' => serde_json::from_str(value).ok(),
        '\'' => Some(
            value
                .strip_prefix('\'')?
                .strip_suffix('\'')?
                .replace("''", "'"),
        ),
        first if first.is_alphanumeric() => Some(
            value
                .split_once(" #")
                .map_or(value, |(text, _)| text)
                .to_owned(),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_bounded_repo_sources_from_a_nested_folder() {
        let project = tempfile::Builder::new()
            .prefix("rakit-ai-")
            .tempdir()
            .unwrap();
        let root = project.path();
        for directory in [".git", "src"] {
            fs::create_dir(root.join(directory)).unwrap();
        }
        fs::write(
            root.join("README.md"),
            "# Video library\n\nA desktop video app.\n",
        )
        .unwrap();
        fs::write(
            root.join("Makefile"),
            "run:\n\ninstall: build\n\tprivate recipe\n",
        )
        .unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(
            outside.path().join("development.md"),
            "Private outside file",
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("docs")).unwrap();

        let cwd = root.join("src");
        let cwd = cwd.to_str().unwrap();
        let stopped = AtomicBool::new(false);
        let intro = collect(cwd, "repo ini tentang apa?", &stopped);
        assert_eq!(intro.len(), 1);
        assert_eq!(intro[0].source.path, "README.md");
        assert!(intro[0].text.contains("desktop video app"));
        let install = collect(cwd, "maksud aku install ke app", &stopped);
        assert_eq!(install.len(), 2);
        assert_eq!(install[1].source.path, "Makefile");
        assert_eq!(install[1].source.start_line, 3);
        assert_eq!(install[1].source.end_line, 3);
        assert_eq!(install[1].text.trim_end(), "install: build");
        assert!(collect(cwd, "cek disk usage", &stopped).is_empty());
        stopped.store(true, Ordering::Release);
        assert!(collect(cwd, "jelaskan repo", &stopped).is_empty());
    }

    #[test]
    fn truncates_on_a_character_boundary() {
        let text = "💡".repeat(900);
        let excerpt = document_excerpt("README.md", &text, None).unwrap();
        assert!(excerpt.text.len() <= 1800);
        assert_eq!(excerpt.source.end_line, 1);
    }

    #[test]
    fn skips_hidden_and_sensitive_working_directories() {
        let project = tempfile::Builder::new()
            .prefix("rakit-ai-")
            .tempdir()
            .unwrap();
        let root = project.path();
        fs::write(root.join("README.md"), "Public overview").unwrap();
        let stopped = AtomicBool::new(false);
        let root_context = collect(root.to_str().unwrap(), "jelaskan repo", &stopped);
        assert_eq!(root_context.len(), 1);
        for name in [".private", "deployment-secrets"] {
            let cwd = root.join(name);
            fs::create_dir(&cwd).unwrap();
            fs::write(cwd.join("release.md"), "Private details").unwrap();
            assert!(project_directory(&cwd).is_none());
            for question in ["baca release.md", "jelaskan repo"] {
                assert!(collect(cwd.to_str().unwrap(), question, &stopped).is_empty());
            }
        }
        fs::create_dir(root.join(".git")).unwrap();
        let cwd = root.join(".private");
        assert!(collect(cwd.to_str().unwrap(), "baca release.md", &stopped,).is_empty());
    }

    #[test]
    fn reads_explicit_text_files_under_the_project_root() {
        let project = tempfile::Builder::new()
            .prefix("rakit-ai-")
            .tempdir()
            .unwrap();
        let root = project.path();
        fs::create_dir(root.join(".git")).unwrap();
        let nested = root.join("docs");
        fs::create_dir(&nested).unwrap();
        let todo = format!("# TODO\n{}- Final task\n", "- Task\n".repeat(1000));
        fs::write(root.join("TODO.md"), todo).unwrap();
        fs::write(nested.join("local notes.md"), "# Local notes\n").unwrap();
        fs::write(nested.join("notes.md"), "Unrelated notes").unwrap();
        fs::write(root.join("README.md"), "Unrelated intro").unwrap();
        std::os::unix::fs::symlink(root.join("TODO.md"), nested.join("link.md")).unwrap();

        let cwd = nested.to_str().unwrap();
        let stopped = AtomicBool::new(false);
        let todo = collect(cwd, "coba check file TODO.md", &stopped);
        assert_eq!(todo.len(), 1);
        assert_eq!(todo[0].source.path, "TODO.md");
        assert_eq!(todo[0].source.end_line, 1002);
        assert!(todo[0].text.ends_with("- Final task\n"));
        let notes = collect(cwd, "baca `local notes.md`", &stopped);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].source.path, "docs/local notes.md");
        assert!(collect(cwd, "baca link.md", &stopped).is_empty());
        assert!(
            requested_files("baca ../TODO.md /tmp/README.md .env secrets.txt example.pem")
                .is_empty()
        );
    }

    #[test]
    fn finds_relevant_tracked_code_without_a_filename() {
        let project = tempfile::Builder::new()
            .prefix("rakit-ai-")
            .tempdir()
            .unwrap();
        let root = project.path();
        let nested = root.join("src");
        fs::create_dir(&nested).unwrap();
        fs::write(root.join("README.md"), "# Project\n").unwrap();
        fs::write(
            nested.join("composer.ts"),
            "const idle = false;\nconst spinner = showSuggestionProgress();\n",
        )
        .unwrap();
        fs::write(
            nested.join("formatter.ts"),
            "const spinner = 'formatting';\n",
        )
        .unwrap();
        fs::write(
            nested.join("credentials.txt"),
            "spinner suggestion private value\n",
        )
        .unwrap();
        for args in [&["init", "-q"][..], &["add", "."][..]] {
            assert!(
                crate::git::command(root.to_str().unwrap())
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        fs::write(
            nested.join("untracked.ts"),
            "spinner suggestion extra match\n",
        )
        .unwrap();
        let cwd = nested.to_str().unwrap();
        let stopped = AtomicBool::new(false);
        let context = collect(cwd, "di mana spinner saran AI dibuat?", &stopped);
        assert_eq!(context.len(), 2);
        assert_eq!(context[0].source.path, "src/composer.ts");
        assert_eq!(context[0].source.end_line, 2);
        assert!(context[0].text.contains("showSuggestionProgress"));
        assert_eq!(context[1].source.path, "src/formatter.ts");
        assert!(collect(cwd, "gimana cek disk usage?", &stopped).is_empty());
    }

    #[test]
    fn keeps_late_matches_on_long_lines_in_the_excerpt() {
        let code = format!("short line\n{}spinner();", "💡".repeat(900));
        let source = code_excerpt("composer.tsx", &code, 1, &["spinner"]).unwrap();
        assert!(source.text.contains("spinner();"));
        assert_eq!(source.source.start_line, 2);
        assert_eq!(source.source.end_line, 2);
        assert!(source.text.len() <= 1800);
    }
}
