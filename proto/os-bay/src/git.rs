//! git plumbing for bays. Reading a bay's work never touches the bay's own index: the patch and the land
//! commit are built in a temporary index next to it.
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_env(dir, args, &[])
}

pub fn git_env(dir: &Path, args: &[&str], env: &[(&str, &Path)]) -> Result<String, String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args);
    // No pager, no prompts, no editor: every call is a batch call.
    c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_PAGER", "cat").env("GIT_EDITOR", "true");
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(format!("git {}: {}", args.first().copied().unwrap_or(""), if err.is_empty() { "failed".into() } else { err }))
    }
}

/// The repo's top folder, for any folder inside it.
pub fn toplevel(dir: &Path) -> Result<PathBuf, String> {
    let top = git(dir, &["rev-parse", "--show-toplevel"]).map_err(|_| format!("{} is not inside a git repository", dir.display()))?;
    Ok(PathBuf::from(top.trim()))
}

pub fn head(dir: &Path) -> Result<String, String> {
    Ok(git(dir, &["rev-parse", "--verify", "HEAD^{commit}"]).map_err(|_| format!("{} has no commit yet", dir.display()))?.trim().to_string())
}

pub fn is_dirty(dir: &Path) -> bool {
    git(dir, &["status", "--porcelain", "--untracked-files=normal"]).is_ok_and(|s| !s.trim().is_empty())
}

fn abs_git_dir(tree: &Path) -> Result<PathBuf, String> {
    Ok(PathBuf::from(git(tree, &["rev-parse", "--absolute-git-dir"])?.trim()))
}

/// A copy of the bay's index in a temporary file with every change in the tree added to it (.gitignore
/// respected). Removed when dropped.
struct TempIndex(PathBuf);

impl TempIndex {
    fn new(tree: &Path) -> Result<TempIndex, String> {
        let gd = abs_git_dir(tree)?;
        let path = gd.join(format!("os-bay-index-{}-{}", std::process::id(), crate::meta::now()));
        let real = gd.join("index");
        if real.exists() {
            std::fs::copy(&real, &path).map_err(|e| format!("index copy: {e}"))?;
        }
        let ix = TempIndex(path);
        git_env(tree, &["add", "-A", "--", "."], &[("GIT_INDEX_FILE", &ix.0)])?;
        Ok(ix)
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The bay's whole change against `base` as one patch: commits since the base, staged and unstaged edits
/// and new files (ignored files left out), binary-safe so `git apply` takes it as is.
pub fn patch(tree: &Path, base: &str) -> Result<String, String> {
    let ix = TempIndex::new(tree)?;
    git_env(tree, &["diff", "--cached", "--binary", "--no-color", "--no-ext-diff", base, "--"], &[("GIT_INDEX_FILE", &ix.0)])
}

/// `--shortstat` of the same change ("3 files changed, 10 insertions(+)"; empty when nothing changed).
pub fn shortstat(tree: &Path, base: &str) -> Result<String, String> {
    let ix = TempIndex::new(tree)?;
    Ok(git_env(tree, &["diff", "--cached", "--shortstat", base, "--"], &[("GIT_INDEX_FILE", &ix.0)])?.trim().to_string())
}

/// Commits since the base on the bay's branch.
pub fn ahead(tree: &Path, base: &str) -> usize {
    git(tree, &["rev-list", "--count", &format!("{base}..HEAD")]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// The git tree id of everything in the working folder right now (.gitignore respected).
pub fn worktree_tree(tree: &Path) -> Result<String, String> {
    let ix = TempIndex::new(tree)?;
    Ok(git_env(tree, &["write-tree"], &[("GIT_INDEX_FILE", &ix.0)])?.trim().to_string())
}

/// A commit holding everything in the tree: HEAD itself when the tree matches it, otherwise a new commit
/// on top of HEAD (not on any branch; the bay's branch and index stay as they are).
pub fn snapshot_commit(tree: &Path, message: &str) -> Result<String, String> {
    let head = head(tree)?;
    let written = worktree_tree(tree)?;
    let head_tree = git(tree, &["rev-parse", &format!("{head}^{{tree}}")])?.trim().to_string();
    if written == head_tree {
        return Ok(head);
    }
    // A repo with no identity still gets a commit, signed as the bay.
    let who = git(tree, &["config", "user.email"]).map(|s| !s.trim().is_empty()).unwrap_or(false);
    let mut args: Vec<&str> = Vec::new();
    if !who {
        args.extend(["-c", "user.name=os-bay", "-c", "user.email=os-bay@localhost"]);
    }
    args.extend(["commit-tree", written.as_str(), "-p", head.as_str(), "-m", message]);
    Ok(git(tree, &args)?.trim().to_string())
}

/// Hands the bay's work to the origin repo as branch `branch` (`bay/<name>`): the commit is put on a
/// private ref in the bay, then fetched by the origin. The branch is replaced if it exists; nothing is
/// merged and the origin's checkout is not touched.
pub fn push_back(tree: &Path, origin: &Path, commit: &str, branch: &str) -> Result<(), String> {
    git(tree, &["update-ref", "refs/os-bay/land", commit])?;
    let tree_s = tree.to_string_lossy();
    git(origin, &["fetch", "--no-tags", "--quiet", "--", &tree_s, &format!("+refs/os-bay/land:refs/heads/{branch}")])?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn repo(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-bay-git-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        g(&d, &["init", "-q", "-b", "main"]);
        g(&d, &["config", "user.name", "t"]);
        g(&d, &["config", "user.email", "t@t"]);
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        std::fs::write(d.join(".gitignore"), "ignored/\n.env\n").unwrap();
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-qm", "init"]);
        d
    }

    pub fn g(d: &Path, args: &[&str]) -> String {
        git(d, args).unwrap()
    }

    #[test]
    fn patch_has_commits_edits_and_new_files_but_not_ignored_ones() {
        let d = repo("patch");
        let base = head(&d).unwrap();
        // a commit, an unstaged edit, a staged new file, an untracked file and ignored files
        std::fs::write(d.join("b.txt"), "committed\n").unwrap();
        g(&d, &["add", "b.txt"]);
        g(&d, &["commit", "-qm", "b"]);
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(d.join("staged.txt"), "s\n").unwrap();
        g(&d, &["add", "staged.txt"]);
        std::fs::write(d.join("new.txt"), "fresh\n").unwrap();
        std::fs::create_dir_all(d.join("ignored")).unwrap();
        std::fs::write(d.join("ignored/x"), "no\n").unwrap();
        std::fs::write(d.join(".env"), "SECRET=1\n").unwrap();
        std::fs::write(d.join("bin.dat"), [0u8, 1, 2, 255]).unwrap();
        let status_before = g(&d, &["status", "--porcelain"]);

        let p = patch(&d, &base).unwrap();
        assert!(p.contains("+++ b/b.txt"));
        assert!(p.contains("+two"));
        assert!(p.contains("+++ b/staged.txt"));
        assert!(p.contains("+++ b/new.txt"));
        assert!(p.contains("GIT binary patch"));
        assert!(!p.contains("SECRET"));
        assert!(!p.contains("ignored/x"));
        // The bay's own index is untouched and no temporary index is left behind.
        assert_eq!(g(&d, &["status", "--porcelain"]), status_before);
        let gd = d.join(".git");
        assert!(!std::fs::read_dir(&gd).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("os-bay-index")));

        let st = shortstat(&d, &base).unwrap();
        assert!(st.contains("5 files changed"), "{st}");
        assert_eq!(ahead(&d, &base), 1);

        // The patch applies cleanly to the base.
        let other = repo("patch-apply");
        let pf = other.join("p.patch");
        std::fs::write(&pf, &p).unwrap();
        // `other` has the same content as the base, but its own commit id; apply to the working tree.
        g(&other, &["apply", "--index", pf.to_str().unwrap()]);
        assert_eq!(std::fs::read_to_string(other.join("a.txt")).unwrap(), "one\ntwo\n");
        assert_eq!(std::fs::read_to_string(other.join("new.txt")).unwrap(), "fresh\n");
        std::fs::remove_dir_all(&d).unwrap();
        std::fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn empty_patch_when_nothing_changed() {
        let d = repo("empty");
        let base = head(&d).unwrap();
        assert_eq!(patch(&d, &base).unwrap(), "");
        assert_eq!(shortstat(&d, &base).unwrap(), "");
        assert_eq!(snapshot_commit(&d, "x").unwrap(), base);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn land_fetches_a_branch_into_the_origin_without_touching_it() {
        let origin = repo("origin");
        let base = head(&origin).unwrap();
        let tree = std::env::temp_dir().join(format!("os-bay-git-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tree);
        let out = Command::new("cp").arg("-a").arg(&origin).arg(&tree).status().unwrap();
        assert!(out.success());
        g(&tree, &["checkout", "-q", "-b", "bay/t"]);
        std::fs::write(tree.join("work.txt"), "w\n").unwrap();
        let before = g(&tree, &["status", "--porcelain"]);
        let commit = snapshot_commit(&tree, "bay t: work").unwrap();
        assert_ne!(commit, base);
        // The bay's branch did not move.
        assert_eq!(head(&tree).unwrap(), base);
        assert_eq!(g(&tree, &["status", "--porcelain"]), before);
        push_back(&tree, &origin, &commit, "bay/t").unwrap();
        assert_eq!(g(&origin, &["rev-parse", "bay/t"]).trim(), commit);
        assert_eq!(g(&origin, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "main");
        assert_eq!(head(&origin).unwrap(), base);
        assert!(!origin.join("work.txt").exists());
        // A second land replaces the branch.
        std::fs::write(tree.join("work.txt"), "w2\n").unwrap();
        let c2 = snapshot_commit(&tree, "bay t: work").unwrap();
        push_back(&tree, &origin, &c2, "bay/t").unwrap();
        assert_eq!(g(&origin, &["rev-parse", "bay/t"]).trim(), c2);
        std::fs::remove_dir_all(&origin).unwrap();
        std::fs::remove_dir_all(&tree).unwrap();
    }
}
