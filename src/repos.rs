//! Finding the git repositories in an open folder: the folder itself, and
//! others in its subfolders, the way VS Code's Source Control does
//! (`git.autoRepositoryDetection`, `git.repositoryScanMaxDepth`).
//!
//! Looking is a walk of directory listings, never a `git` command per
//! folder, and it stops at a depth, at a number of folders and at a number of
//! repositories, so a huge tree costs no more than a small one.

use std::path::{Path, PathBuf};

/// The most repositories shown besides the folder's own.
pub const MAX_NESTED: usize = 30;
/// The most folders listed in one look, however deep it was asked to go.
const MAX_DIRS: usize = 4000;
/// Folders that are never worth looking in. As VS Code's
/// `git.repositoryScanIgnoredFolders`, plus build output that gets large.
const SKIPPED: [&str; 7] = [
    ".git",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    ".cache",
];

/// How deep to look for repositories inside the open folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scan {
    /// Look in subfolders at all.
    pub nested: bool,
    /// How many levels of subfolders: 1 is the folder's own children.
    pub depth: u8,
}

/// What a look found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The open folder is itself a repository.
    pub root: bool,
    /// Repositories in subfolders, as `/`-separated paths from the folder,
    /// in order.
    pub nested: Vec<String>,
}

/// Whether `dir` is the top of a git work tree of its own: it has a `.git`
/// folder, or a `.git` file as a submodule has. A linked worktree (a `.git`
/// file pointing into another repository's `worktrees/`) is a checkout of a
/// repository already open, reached from the worktree picker instead.
pub fn is_repo(dir: &Path) -> bool {
    let git = dir.join(".git");
    match std::fs::metadata(&git) {
        Ok(meta) if meta.is_dir() => true,
        Ok(_) => std::fs::read_to_string(&git).is_ok_and(|pointer| {
            pointer.starts_with("gitdir:") && !pointer.replace('\\', "/").contains("/worktrees/")
        }),
        Err(_) => false,
    }
}

/// Looks for repositories in `root` and below it.
pub fn find(root: &Path, scan: Scan) -> Found {
    let mut found = Found {
        root: root.join(".git").exists(),
        nested: Vec::new(),
    };
    if !scan.nested || scan.depth == 0 {
        return found;
    }
    // Breadth first, so the shallowest repositories win when there are too many.
    let mut level = vec![(root.to_owned(), String::new())];
    let mut listed = 0;
    'look: for _ in 0..scan.depth {
        let mut next = Vec::new();
        for (dir, rel) in level {
            if listed >= MAX_DIRS {
                break;
            }
            listed += 1;
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<(PathBuf, String)> = entries
                .flatten()
                // Not following links: they can loop, or lead out of the folder.
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter_map(|e| {
                    let name = e.file_name().into_string().ok()?;
                    (!SKIPPED.contains(&name.as_str())).then(|| {
                        let child = if rel.is_empty() {
                            name
                        } else {
                            format!("{rel}/{name}")
                        };
                        (e.path(), child)
                    })
                })
                .collect();
            children.sort_by(|a, b| a.1.cmp(&b.1));
            for (path, child) in children {
                if is_repo(&path) {
                    if found.nested.len() >= MAX_NESTED {
                        break 'look;
                    }
                    found.nested.push(child.clone());
                }
                // Repositories can hold repositories (submodules, vendored clones).
                next.push((path, child));
            }
        }
        level = next;
    }
    found.nested.sort();
    found
}

/// Which of `prefixes` (paths of repositories in the folder, `""` for the
/// folder itself) a file belongs to: the deepest one it is inside.
pub fn owner<'a>(prefixes: impl IntoIterator<Item = &'a str>, rel: &str) -> Option<usize> {
    prefixes
        .into_iter()
        .enumerate()
        .filter(|(_, prefix)| inside(prefix, rel))
        .max_by_key(|(_, prefix)| prefix.len())
        .map(|(i, _)| i)
}

/// Whether `rel` is within the repository at `prefix`.
fn inside(prefix: &str, rel: &str) -> bool {
    prefix.is_empty()
        || rel
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A path within the repository at `prefix`, as a path from the folder.
pub fn join(prefix: &str, path: &str) -> String {
    if prefix.is_empty() {
        path.to_owned()
    } else {
        format!("{prefix}/{path}")
    }
}

/// A path from the folder, as a path within the repository at `prefix`.
pub fn within<'a>(prefix: &str, rel: &'a str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(rel);
    }
    rel.strip_prefix(prefix)?.strip_prefix('/')
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A folder for a test, removed when dropped.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("feather-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// Makes a repository at `rel` with one committed file and returns its path.
        pub fn repo(&self, rel: &str) -> PathBuf {
            let dir = if rel.is_empty() {
                self.0.clone()
            } else {
                self.0.join(rel)
            };
            std::fs::create_dir_all(&dir).unwrap();
            git(&dir, &["init", "-q", "-b", "main"]);
            git(&dir, &["config", "user.email", "test@example.com"]);
            git(&dir, &["config", "user.name", "Test"]);
            git(&dir, &["config", "commit.gpgsign", "false"]);
            git(&dir, &["config", "core.autocrlf", "false"]);
            std::fs::write(dir.join("README.md"), format!("# {rel}\n")).unwrap();
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-q", "-m", "first"]);
            dir
        }

        pub fn write(&self, rel: &str, content: &str) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    const SCAN: Scan = Scan {
        nested: true,
        depth: 2,
    };

    #[test]
    fn finds_repositories_in_subfolders_to_a_depth() {
        let dir = TempDir::new("scan-nested");
        dir.repo("app");
        dir.repo("libs/core");
        dir.repo("libs/core/vendor/deep");
        dir.repo("a/b/too-deep");
        dir.repo("node_modules/pkg");
        dir.write("plain/notes.txt", "not a repository\n");

        let found = find(&dir.0, SCAN);
        assert!(!found.root, "the folder itself is not a repository");
        assert_eq!(found.nested, ["app", "libs/core"]);

        let deeper = find(&dir.0, Scan { depth: 4, ..SCAN });
        assert_eq!(
            deeper.nested,
            ["a/b/too-deep", "app", "libs/core", "libs/core/vendor/deep"]
        );
        let shallow = find(&dir.0, Scan { depth: 1, ..SCAN });
        assert_eq!(shallow.nested, ["app"]);
        let off = find(
            &dir.0,
            Scan {
                nested: false,
                ..SCAN
            },
        );
        assert!(off.nested.is_empty());
    }

    #[test]
    fn the_folder_itself_and_its_worktrees() {
        let dir = TempDir::new("scan-root");
        dir.repo("");
        dir.repo("tools/plugin");
        git(
            &dir.0,
            &[
                "worktree",
                "add",
                "-q",
                ".worktrees/feature",
                "-b",
                "feature",
            ],
        );
        let found = find(&dir.0, SCAN);
        assert!(found.root);
        // The linked worktree is this same repository: not listed again.
        assert_eq!(found.nested, ["tools/plugin"]);
    }

    #[test]
    fn stops_at_the_most_repositories() {
        let dir = TempDir::new("scan-many");
        for i in 0..MAX_NESTED + 3 {
            std::fs::create_dir_all(dir.0.join(format!("r{i:02}/.git"))).unwrap();
        }
        assert_eq!(find(&dir.0, SCAN).nested.len(), MAX_NESTED);
    }

    #[test]
    fn files_belong_to_the_deepest_repository_they_are_in() {
        let prefixes = ["", "libs/core", "libs/core/vendor/x", "app"];
        let of = |rel| owner(prefixes, rel);
        assert_eq!(of("README.md"), Some(0));
        assert_eq!(of("libs/core/src/a.rs"), Some(1));
        assert_eq!(of("libs/core"), Some(1));
        assert_eq!(of("libs/core-old/a.rs"), Some(0), "only whole folder names");
        assert_eq!(of("libs/core/vendor/x/y.c"), Some(2));
        assert_eq!(of("app/main.rs"), Some(3));
        assert_eq!(owner(["app"], "docs/a.md"), None);

        assert_eq!(join("", "a.rs"), "a.rs");
        assert_eq!(join("libs/core", "a.rs"), "libs/core/a.rs");
        assert_eq!(within("libs/core", "libs/core/src/a.rs"), Some("src/a.rs"));
        assert_eq!(within("", "src/a.rs"), Some("src/a.rs"));
        assert_eq!(within("libs/core", "libs/core-old/a.rs"), None);
    }
}
