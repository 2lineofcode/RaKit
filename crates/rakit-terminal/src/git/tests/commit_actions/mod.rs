//! Real Git repositories shared by the commit action scenarios.
use super::*;
use crate::git::{Repository, run};
use std::{fs, path::Path};

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        repo.git(&["init", "--quiet", "-b", "main"]);
        repo.git(&["config", "user.name", "Fixture"]);
        repo.git(&["config", "user.email", "fixture@example.invalid"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.hooksPath", "/dev/null"]);
        repo
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn cwd(&self) -> &str {
        self.path().to_str().unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        run(self.cwd(), args, &AtomicBool::new(false))
            .unwrap()
            .trim_end()
            .to_owned()
    }

    fn file(&self, path: &str, contents: &str) {
        fs::write(self.path().join(path), contents).unwrap();
    }

    fn commit_file(&self, path: &str, message: &str) -> String {
        self.file(path, message);
        self.git(&["add", "--", path]);
        self.git(&["commit", "-m", message, "-m", "message body"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn commit(&self, name: &str) -> String {
        self.file("file", &format!("{name}\n"));
        self.git(&["add", "file"]);
        self.git(&["commit", "--allow-empty", "-m", name]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn request(&self, action: &str, hashes: &[String]) -> Result<Request, String> {
        let ctx = context(&local(
            self.cwd(),
            "context::::::",
            "",
            &AtomicBool::new(false),
        )?)?;
        Ok(Request {
            action: action.into(),
            hashes: hashes.to_vec(),
            head: ctx.head,
            reference: ctx.reference,
            destination: String::new(),
            name: String::new(),
            mode: String::new(),
            message: String::new(),
            stash: String::new(),
            stash_message: String::new(),
        })
    }

    fn action(
        &self,
        action: &str,
        selection: &str,
        destination: &str,
        message: &str,
    ) -> Result<String, String> {
        Repository::Local(self.cwd()).commit_action(
            action,
            selection,
            destination,
            "",
            message,
            &AtomicBool::new(false),
        )
    }

    fn capture(&self, hashes: &str) -> String {
        let context = context(&self.action("context", "", "", "").unwrap()).unwrap();
        format!("{}:{}:{hashes}", context.head, context.reference)
    }
}

fn perform(
    repo: &Repo,
    action: &str,
    hashes: &[String],
    destination: &str,
    name: &str,
    mode: &str,
) -> Result<String, String> {
    let mut request = repo.request(action, hashes)?;
    request.destination = destination.into();
    request.name = name.into();
    request.mode = mode.into();
    if action == "squash" {
        request.message = "first message\n\nsecond message".into();
    }
    deliver(repo, &request)
}

fn reword(repo: &Repo, target: &str, message: &str) -> Result<String, String> {
    let mut request = repo.request("reword", &[target.into()])?;
    request.message = message.into();
    deliver(repo, &request)
}

fn stashed_request(repo: &Repo, action: &str, target: &str, policy: &str) -> Request {
    let mut request = repo.request(action, &[target.into()]).unwrap();
    request.stash = policy.into();
    request.stash_message = "draft 日本 $() `literal`".into();
    if action == "reword" {
        request.message = "edited with dirty files".into();
    }
    request
}

fn deliver(repo: &Repo, request: &Request) -> Result<String, String> {
    result(
        local(
            repo.cwd(),
            &request.payload()?,
            &request.message,
            &AtomicBool::new(false),
        )?,
        &request.action,
    )
}

mod cancellation;
mod conflicts;
mod ignored_paths;
mod operations;
mod reword;
mod squash_fixup;
mod stash_actions;
mod stash_policy;
mod validation;
