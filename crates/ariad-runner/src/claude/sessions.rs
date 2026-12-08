//! Claude Code's session store: `<store>/<encoded cwd>/<session id>.jsonl`,
//! one JSON object per line.
//!
//! The folder name replaces every character of the working directory that is
//! not an ASCII letter or digit with `-`. That is lossy (`/x/a-b` and `/x/a/b`
//! share a folder), so a transcript belongs to a repo only when the `cwd` it
//! records lies inside the repo.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::adapter::{SessionInfo, SessionOrigin};

/// Bytes read from the start of a transcript for its cwd, origin and title.
const HEAD_BYTES: u64 = 256 * 1024;
/// Bytes read from the end of a transcript for its last reply.
const TAIL_BYTES: u64 = 512 * 1024;
const TITLE_CHARS: usize = 140;
const LAST_CHARS: usize = 280;

/// Session ids are UUIDs. Checking the shape also keeps an id from naming a
/// path outside the store.
pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Sessions whose working directory is `repo` or inside it, newest first.
pub(super) fn list(store: &Path, repo: &Path, limit: usize) -> Vec<SessionInfo> {
    let mut seen = HashSet::new();
    let mut files: Vec<(SystemTime, PathBuf, PathBuf)> = Vec::new();
    for dir in candidate_dirs(store, repo) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            let is_session = path.extension().is_some_and(|x| x == "jsonl")
                && path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(valid_id);
            if !is_session || !seen.insert(path.clone()) {
                continue;
            }
            if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                files.push((t, path, dir.clone()));
            }
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files
        .into_iter()
        .filter_map(|(_, path, dir)| summarize(&path, &dir, repo))
        .take(limit)
        .collect()
}

/// The session `id` if it was started in `repo` or a folder inside it.
pub(super) fn find(store: &Path, repo: &Path, id: &str) -> Option<SessionInfo> {
    if !valid_id(id) {
        return None;
    }
    candidate_dirs(store, repo).into_iter().find_map(|dir| {
        let path = dir.join(format!("{id}.jsonl"));
        if path.is_file() {
            summarize(&path, &dir, repo)
        } else {
            None
        }
    })
}

/// The store folder name for sessions started in `path`.
fn encode(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Folders that can hold sessions started in `repo` or a folder inside it.
fn candidate_dirs(store: &Path, repo: &Path) -> Vec<PathBuf> {
    let own = encode(repo);
    let nested = format!("{own}-");
    let Ok(entries) = std::fs::read_dir(store) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n == own || n.starts_with(&nested))
        })
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

fn summarize(path: &Path, dir: &Path, repo: &Path) -> Option<SessionInfo> {
    let id = path.file_stem()?.to_str()?.to_owned();
    let updated = path.metadata().ok()?.modified().ok()?;
    let head = read_range(path, Range::Head(HEAD_BYTES));
    let cwd = recorded_cwd(&head)
        .or_else(|| (dir.file_name()? == encode(repo).as_str()).then(|| repo.to_owned()))?;
    if !cwd.starts_with(repo) {
        return None;
    }

    let mut title = None;
    let mut origin = None;
    for (msg, entrypoint) in head.lines().filter_map(parse_message) {
        origin = origin.or(entrypoint);
        if msg.user {
            title = Some(msg.text);
            break;
        }
    }
    let tail = read_range(path, Range::Tail(TAIL_BYTES));
    let title = title
        .or_else(|| last_prompt(&tail))
        .unwrap_or_else(|| "(untitled session)".to_owned());
    let last = tail
        .lines()
        .rev()
        .filter_map(parse_message)
        .find(|(m, _)| !m.user)
        .map(|(m, _)| m.text)
        .unwrap_or_default();

    Some(SessionInfo {
        id,
        cwd,
        updated,
        title: truncate(title.lines().next().unwrap_or(""), TITLE_CHARS),
        last: truncate(&last, LAST_CHARS),
        origin: match origin.as_deref() {
            Some("cli") => SessionOrigin::Terminal,
            _ => SessionOrigin::Headless,
        },
    })
}

/// The working directory the first entry that records one names.
fn recorded_cwd(head: &str) -> Option<PathBuf> {
    head.lines().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        v.get("cwd")?.as_str().map(PathBuf::from)
    })
}

struct Message {
    user: bool,
    text: String,
}

/// A user prompt or assistant reply from one transcript line, with the
/// entrypoint that wrote it. Tool calls and results, subagent (sidechain) and
/// meta entries, and prompts Claude Code injects as `<...>` blocks are skipped.
fn parse_message(line: &str) -> Option<(Message, Option<String>)> {
    let v: Value = serde_json::from_str(line).ok()?;
    let user = match v.get("type")?.as_str()? {
        "user" => true,
        "assistant" => false,
        _ => return None,
    };
    let flag = |k| v.get(k).and_then(Value::as_bool) == Some(true);
    if flag("isSidechain") || flag("isMeta") {
        return None;
    }
    let text = match v.get("message")?.get("content")? {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter(|i| i.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|i| i.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let text = text.trim();
    if text.is_empty() || (user && text.starts_with('<')) {
        return None;
    }
    let entrypoint = v
        .get("entrypoint")
        .and_then(Value::as_str)
        .map(String::from);
    Some((
        Message {
            user,
            text: text.to_owned(),
        },
        entrypoint,
    ))
}

/// The last prompt Claude Code recorded, for sessions with no plain first
/// prompt (one that began with a slash command, for example).
fn last_prompt(tail: &str) -> Option<String> {
    tail.lines().rev().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        (v.get("type")?.as_str()? == "last-prompt").then_some(())?;
        let t = v.get("lastPrompt")?.as_str()?.trim();
        (!t.is_empty()).then(|| t.to_owned())
    })
}

enum Range {
    Head(u64),
    Tail(u64),
}

/// Part of a transcript as text; a tail starts at a line boundary. Empty when
/// the file cannot be read.
fn read_range(path: &Path, range: Range) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let mut buf = Vec::new();
    match range {
        Range::Head(len) => {
            let _ = f.take(len).read_to_end(&mut buf);
        }
        Range::Tail(len) => {
            let size = f.metadata().map(|m| m.len()).unwrap_or(0);
            if f.seek(SeekFrom::Start(size.saturating_sub(len))).is_err() {
                return String::new();
            }
            let _ = f.read_to_end(&mut buf);
            if size > len
                && let Some(i) = buf.iter().position(|&b| b == b'\n')
            {
                buf.drain(..=i);
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use super::*;

    /// A fresh, empty store folder, removed on drop.
    struct TempStore(PathBuf);

    impl TempStore {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "ariad-claude-store-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempStore(dir)
        }

        /// Writes a transcript for a session started in `cwd`, last changed
        /// `age_s` seconds ago.
        fn session(&self, cwd: &str, id: &str, lines: &[Value], age_s: u64) -> PathBuf {
            let dir = self.0.join(encode(Path::new(cwd)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("{id}.jsonl"));
            let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
            std::fs::write(&path, body).unwrap();
            let f = File::options().write(true).open(&path).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(age_s))
                .unwrap();
            path
        }
    }

    impl Drop for TempStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn user(cwd: &str, text: &str) -> Value {
        serde_json::json!({"type": "user", "cwd": cwd, "entrypoint": "cli",
                           "isSidechain": false, "message": {"role": "user", "content": text}})
    }

    fn reply(text: &str) -> Value {
        serde_json::json!({"type": "assistant", "isSidechain": false,
                           "message": {"content": [{"type": "text", "text": text}]}})
    }

    const A: &str = "00000000-0000-0000-0000-00000000000a";
    const B: &str = "00000000-0000-0000-0000-00000000000b";
    const C: &str = "00000000-0000-0000-0000-00000000000c";
    const D: &str = "00000000-0000-0000-0000-00000000000d";

    #[test]
    fn encodes_folder_names_like_claude_code() {
        assert_eq!(
            encode(Path::new("/private/tmp/claude-501/-Users-x/repo.v2")),
            "-private-tmp-claude-501--Users-x-repo-v2"
        );
    }

    #[test]
    fn reads_title_last_reply_and_origin_from_a_transcript() {
        let store = TempStore::new();
        let cwd = "/u/api";
        store.session(
            cwd,
            A,
            &[
                serde_json::json!({"type": "session-owner", "sessionId": A}),
                user(cwd, "<command-name>/clear</command-name>"),
                user(cwd, "Fix the login bug\nplease"),
                serde_json::json!({"type": "assistant", "isSidechain": false,
                    "message": {"content": [{"type": "tool_use", "name": "Read"}]}}),
                serde_json::json!({"type": "user", "isSidechain": false,
                    "message": {"content": [{"type": "tool_result", "content": "..."}]}}),
                serde_json::json!({"type": "assistant", "isSidechain": true,
                    "message": {"content": [{"type": "text", "text": "subagent noise"}]}}),
                reply("Fixed it in auth.rs."),
            ],
            0,
        );
        let s = find(&store.0, Path::new(cwd), A).unwrap();
        assert_eq!(s.id, A);
        assert_eq!(s.cwd, Path::new(cwd));
        assert_eq!(s.title, "Fix the login bug");
        assert_eq!(s.last, "Fixed it in auth.rs.");
        assert_eq!(s.origin, SessionOrigin::Terminal);
    }

    #[test]
    fn lists_sessions_in_the_repo_and_its_subfolders_newest_first() {
        let store = TempStore::new();
        store.session("/u/p", A, &[user("/u/p", "top level")], 30);
        store.session(
            "/u/p/ripwire/src",
            B,
            &[user("/u/p/ripwire/src", "in a subfolder")],
            10,
        );
        store.session(
            "/u/p/api",
            C,
            &[
                user("/u/p/api", "<command-name>/init</command-name>"),
                serde_json::json!({"type": "last-prompt", "lastPrompt": "/init"}),
            ],
            20,
        );
        store.session("/u/p-other", D, &[user("/u/p-other", "sibling")], 0);
        std::fs::write(
            store.0.join(encode(Path::new("/u/p"))).join("notes.jsonl"),
            "",
        )
        .unwrap();

        let ids = |limit| -> Vec<String> {
            list(&store.0, Path::new("/u/p"), limit)
                .into_iter()
                .map(|s| s.id)
                .collect()
        };
        assert_eq!(ids(10), [B, C, A]);
        assert_eq!(ids(2), [B, C]);

        let sub = find(&store.0, Path::new("/u/p"), B).unwrap();
        assert_eq!(sub.cwd, Path::new("/u/p/ripwire/src"));
        let init = find(&store.0, Path::new("/u/p"), C).unwrap();
        assert_eq!(init.title, "/init");

        assert!(find(&store.0, Path::new("/u/p"), D).is_none());
        assert!(find(&store.0, Path::new("/u/p/api"), B).is_none());
        assert!(find(&store.0, Path::new("/u/p"), "../../etc/passwd").is_none());
    }

    #[test]
    fn a_colliding_folder_name_is_settled_by_the_recorded_cwd() {
        let store = TempStore::new();
        // `/u/a-b` encodes to the same folder as `/u/a/b`.
        store.session("/u/a-b", A, &[user("/u/a-b", "hyphenated")], 0);
        assert!(find(&store.0, Path::new("/u/a"), A).is_none());
        assert_eq!(list(&store.0, Path::new("/u/a-b"), 5).len(), 1);
    }

    #[test]
    fn a_transcript_without_cwd_belongs_to_its_own_folder_only() {
        let store = TempStore::new();
        let reply_only = [reply("hello")];
        store.session("/u/p", A, &reply_only, 0);
        store.session("/u/p/sub", B, &reply_only, 0);
        let s = find(&store.0, Path::new("/u/p"), A).unwrap();
        assert_eq!(s.cwd, Path::new("/u/p"));
        assert_eq!(s.title, "(untitled session)");
        assert_eq!(s.origin, SessionOrigin::Headless);
        assert!(find(&store.0, Path::new("/u/p"), B).is_none());
    }

    #[test]
    fn long_text_is_shortened() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abcd", 4), "abcd");
    }

    #[test]
    fn missing_store_lists_nothing() {
        assert!(list(Path::new("/nonexistent/ariad"), Path::new("/u"), 5).is_empty());
    }
}
