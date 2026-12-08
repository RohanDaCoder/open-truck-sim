//! `wts-lint`: runs every rule of the lib over the tracked files of the repo it is started in.
//! Prints one line per violation (`path:line: [rule] message`) and exits 1 if there is any.

use std::collections::HashSet;
use std::process::{Command, ExitCode};

use wts_lint::{ROOT_FILES, Violation, check_file, check_path, check_root_budget, is_binary};

fn git(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| format!("running git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(out.stdout)
}

fn main() -> ExitCode {
    let root = match git(&["rev-parse", "--show-toplevel"]) {
        Ok(r) => String::from_utf8_lossy(&r).trim().to_string(),
        Err(e) => {
            eprintln!("wts-lint: {e}");
            return ExitCode::from(2);
        }
    };
    let listed = match git(&["-C", &root, "ls-files", "-z"]) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("wts-lint: {e}");
            return ExitCode::from(2);
        }
    };
    let files: Vec<String> = listed
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    let mut known: HashSet<String> = HashSet::new();
    for f in &files {
        let mut p = f.as_str();
        known.insert(p.to_string());
        while let Some((dir, _)) = p.rsplit_once('/') {
            known.insert(dir.to_string());
            p = dir;
        }
    }
    let exists = |p: &str| known.contains(p);
    let mut bad: Vec<Violation> = Vec::new();
    let mut root_sizes = Vec::new();
    for f in &files {
        bad.extend(check_path(f));
        let Ok(bytes) = std::fs::read(format!("{root}/{f}")) else {
            continue;
        };
        if ROOT_FILES.contains(&f.as_str()) {
            root_sizes.push((f.as_str(), bytes.len()));
        }
        if is_binary(f) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        bad.extend(check_file(f, text, &exists));
    }
    bad.extend(check_root_budget(&root_sizes));
    for b in &bad {
        println!("{b}");
    }
    if bad.is_empty() {
        println!("wts-lint: {} tracked files, all rules pass", files.len());
        ExitCode::SUCCESS
    } else {
        println!(
            "wts-lint: {} violations (rules: crates/wts-lint/src/lib.rs)",
            bad.len()
        );
        ExitCode::FAILURE
    }
}
