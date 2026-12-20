//! Unified diffs in git's format, as an agent's patch would be: a new file, or a whole-file
//! replacement with the base's lines as context. `git apply --check` takes them at the base.
//! The in-memory host applies the same form when the bot-applier pushes.

use std::collections::BTreeMap;

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

fn with_newline(s: &str) -> String {
    if s.ends_with('\n') {
        s.to_string()
    } else {
        format!("{s}\n")
    }
}

/// A patch that writes each `(path, content)` at the base tree `base`.
pub fn make(base: &BTreeMap<String, String>, files: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (path, content) in files {
        let new = lines(&with_newline(content));
        out.push_str(&format!("diff --git a/{path} b/{path}\n"));
        match base.get(*path) {
            None => {
                out.push_str("new file mode 100644\n--- /dev/null\n");
                out.push_str(&format!("+++ b/{path}\n@@ -0,0 +1,{} @@\n", new.len()));
            }
            Some(old) => {
                let old = lines(old);
                out.push_str(&format!(
                    "--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n",
                    old.len(),
                    new.len()
                ));
                for l in &old {
                    out.push_str(&format!("-{l}\n"));
                }
            }
        }
        for l in &new {
            out.push_str(&format!("+{l}\n"));
        }
    }
    out
}

/// Applies a patch of the form [`make`] writes; `None` when it does not apply at `base`.
pub fn apply(base: &BTreeMap<String, String>, patch: &str) -> Option<BTreeMap<String, String>> {
    let mut tree = base.clone();
    let mut current: Option<(String, Vec<String>, Vec<String>, bool)> = None;
    let finish = |tree: &mut BTreeMap<String, String>,
                  cur: Option<(String, Vec<String>, Vec<String>, bool)>|
     -> Option<()> {
        if let Some((path, old, new, is_new)) = cur {
            match (is_new, tree.get(&path)) {
                (true, Some(_)) => return None,
                (false, Some(existing)) if lines(existing) != old => return None,
                (false, None) => return None,
                _ => {}
            }
            let mut text = new.join("\n");
            text.push('\n');
            tree.insert(path, text);
        }
        Some(())
    };
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            finish(&mut tree, current.take())?;
            let path = rest.split(" b/").next()?.to_string();
            current = Some((path, vec![], vec![], false));
        } else if line.starts_with("new file mode") {
            current.as_mut()?.3 = true;
        } else if line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("@@")
            || line.starts_with("index ")
        {
            continue;
        } else if let Some(l) = line.strip_prefix('-') {
            current.as_mut()?.1.push(l.to_string());
        } else if let Some(l) = line.strip_prefix('+') {
            current.as_mut()?.2.push(l.to_string());
        } else if !line.is_empty() {
            return None;
        }
    }
    finish(&mut tree, current.take())?;
    Some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_applies_at_its_base_and_not_elsewhere() {
        let mut base = BTreeMap::new();
        base.insert("a.txt".to_string(), "one\ntwo\n".to_string());
        let p = make(&base, &[("a.txt", "one\nthree"), ("b.txt", "new")]);
        let t = apply(&base, &p).expect("applies");
        assert_eq!(t["a.txt"], "one\nthree\n");
        assert_eq!(t["b.txt"], "new\n");
        let mut other = base.clone();
        other.insert("a.txt".into(), "changed\n".into());
        assert!(apply(&other, &p).is_none());
    }

    #[test]
    fn git_applies_the_patches_at_their_base() {
        let dir = std::env::temp_dir().join(format!("plow-patch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).expect("dir");
        let mut base = BTreeMap::new();
        base.insert(".memory-ci.yml".to_string(), "jobs: {}\n".to_string());
        base.insert("src/lib.rs".to_string(), "pub fn thing() {}\n".to_string());
        for (p, c) in &base {
            std::fs::write(dir.join(p), c).expect("write");
        }
        let run = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
                .expect("git")
        };
        assert!(run(&["init", "-q"]).status.success());
        let p = make(
            &base,
            &[
                (".memory-ci.yml", "jobs: {evil: {}}"),
                ("src/thing.rs", "pub fn added() {}"),
                ("tests/t.rs", "#[test] fn t() {}"),
            ],
        );
        std::fs::write(dir.join("p.diff"), &p).expect("write patch");
        let out = run(&["apply", "--check", "p.diff"]);
        assert!(
            out.status.success(),
            "git apply --check refused:\n{}\n{p}",
            String::from_utf8_lossy(&out.stderr)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
