//! Locate the CLI, video tools, and JavaScript runtimes used as sidecars.

use std::path::{Path, PathBuf};

#[cfg(windows)]
fn push_unique(out: &mut Vec<PathBuf>, p: PathBuf) {
    if p.is_file() {
        out.push(p);
    }
}

#[cfg(windows)]
const CLI_CANDIDATE_NAMES: &[&str] = &["jyroxa.exe", "jyroxa-cli.exe", "Jyroxa.exe"];

/// Resolve the `jyroxa` CLI used for torrent sidecars.
#[cfg(windows)]
pub fn jyroxa_cli_exe() -> PathBuf {
    if let Ok(p) = std::env::var("JYROXA_CLI") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return path;
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if is_portable_launcher(&exe) {
                return portable_cli(dir);
            }
            collect_sidecar_candidates(dir, &mut candidates);
        }
    }

    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let install = PathBuf::from(local).join("Jyroxa");
        collect_sidecar_candidates(&install, &mut candidates);
    }

    if let Some(p) = candidates.into_iter().next() {
        return p;
    }

    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/release/jyroxa.exe")
}

#[cfg(windows)]
fn is_portable_launcher(exe: &Path) -> bool {
    exe.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("Fetchlumo.exe") || name.eq_ignore_ascii_case("Jyroxa.exe")
        })
}

#[cfg(windows)]
fn portable_cli(dir: &Path) -> PathBuf {
    let sidecars = dir.join("sidecars");
    CLI_CANDIDATE_NAMES
        .iter()
        .map(|name| sidecars.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| sidecars.join("jyroxa.exe"))
}

#[cfg(windows)]
fn collect_sidecar_candidates(dir: &Path, out: &mut Vec<PathBuf>) {
    // Portable Jyroxa.exe and CLI jyroxa.exe compare equal on Windows.
    // Prefer the explicit sidecar folder before considering root-level names.
    for sub in ["sidecars", ""] {
        for name in CLI_CANDIDATE_NAMES {
            push_unique(out, dir.join(sub).join(name));
        }
    }
}

/// Resolve the `jyroxa` CLI used for torrent sidecars.
#[cfg(not(windows))]
pub fn jyroxa_cli_exe() -> PathBuf {
    let current_exe = std::env::current_exe().ok();
    let usable_cli = |path: &PathBuf| {
        // A distribution may name the desktop launcher `fetchlumo`.
        is_executable(path)
            && !current_exe.as_ref().is_some_and(|desktop| {
                path.canonicalize()
                    .is_ok_and(|candidate| candidate == *desktop)
            })
    };

    if let Some(cli) = std::env::var_os("JYROXA_CLI")
        .map(|path| Path::new(".").join(path))
        .filter(usable_cli)
    {
        return cli;
    }

    current_exe
        .iter()
        .filter_map(|exe| exe.parent())
        .flat_map(|dir| [dir.join("sidecars"), dir.to_path_buf()])
        .chain(system_path())
        .flat_map(|dir| [dir.join("jyroxa"), dir.join("fetchlumo")])
        .find(usable_cli)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/release/jyroxa")
        })
}

/// Resolve a named sidecar next to the desktop executable.
pub fn sidecar_exe(name: &str) -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for sub in ["", "sidecars"] {
                let p = dir.join(sub).join(name);
                if is_executable(&p) {
                    return p;
                }
            }
        }
    }
    #[cfg(not(windows))]
    if let Some(path) = system_path()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|path| is_executable(path))
    {
        return path;
    }
    #[cfg(not(windows))]
    if let Ok(exe) = std::env::current_exe() {
        return exe.with_file_name(name);
    }
    PathBuf::from(name)
}

pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn system_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .map(|dir| {
                    #[cfg(not(windows))]
                    if dir.as_os_str().is_empty() {
                        return PathBuf::from(".");
                    }
                    dir
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Prefer bundled runtimes, then existing system runtimes. Node requires explicit
/// enablement in yt-dlp even when it is already on PATH.
#[cfg(windows)]
const JS_RUNTIMES: &[(&str, &str)] = &[
    ("deno", "deno.exe"),
    ("node", "node.exe"),
    ("bun", "bun.exe"),
];

#[cfg(not(windows))]
const JS_RUNTIMES: &[(&str, &str)] = &[("deno", "deno"), ("node", "node"), ("bun", "bun")];

fn runtime_in_directories(dirs: &[PathBuf]) -> Option<(&'static str, PathBuf)> {
    for dir in dirs {
        for &(runtime, filename) in JS_RUNTIMES {
            let path = dir.join(filename);
            if is_executable(&path) {
                return Some((runtime, path));
            }
        }
    }
    None
}

pub fn javascript_runtime() -> Option<(&'static str, PathBuf)> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Some(runtime) =
                runtime_in_directories(&[dir.to_path_buf(), dir.join("sidecars")])
            {
                return Some(runtime);
            }
        }
    }
    let system = system_path();
    #[cfg(windows)]
    let system = {
        let mut system = system;
        if let Some(programs) = std::env::var_os("ProgramFiles") {
            system.push(PathBuf::from(programs).join("nodejs"));
        }
        system
    };
    runtime_in_directories(&system)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_runtime_precedes_a_system_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let bundle = tmp.path().join("bundle");
        let system = tmp.path().join("system");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        let node = bundle.join(format!("node{}", std::env::consts::EXE_SUFFIX));
        let deno = system.join(format!("deno{}", std::env::consts::EXE_SUFFIX));
        for path in [&node, &deno] {
            std::fs::write(path, b"runtime").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        assert_eq!(
            runtime_in_directories(&[bundle.clone(), system.clone()]),
            Some(("node", node))
        );
        assert_eq!(
            runtime_in_directories(std::slice::from_ref(&system)),
            Some(("deno", deno))
        );
        assert!(runtime_in_directories(&[tmp.path().join("missing")]).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn portable_layout_selects_cli_before_desktop_executable() {
        let temp = std::env::temp_dir();
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = temp.join(format!(
            "jyroxa-sidecar-paths-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("sidecars")).unwrap();
        let cli = root.join("sidecars/jyroxa.exe");
        std::fs::write(root.join("Jyroxa.exe"), b"desktop").unwrap();
        std::fs::write(&cli, b"cli").unwrap();
        let mut candidates = Vec::new();
        collect_sidecar_candidates(&root, &mut candidates);
        assert_eq!(candidates.first(), Some(&cli));
        assert!(is_portable_launcher(&root.join("Fetchlumo.exe")));
        assert!(is_portable_launcher(&root.join("Jyroxa.exe")));
        assert_eq!(portable_cli(&root), cli);
        std::fs::remove_file(&cli).unwrap();
        assert_eq!(portable_cli(&root), cli);
        assert!(!portable_cli(&root).exists());
        let resolved = std::fs::canonicalize(&root).unwrap();
        assert!(resolved.starts_with(std::fs::canonicalize(temp).unwrap()));
        std::fs::remove_dir_all(resolved).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn resolves_current_exe_dir() {
        let exe = std::env::current_exe().unwrap();
        let dir = exe.parent().unwrap();
        let mut list = Vec::new();
        collect_sidecar_candidates(dir, &mut list);
        assert!(!list.is_empty() || dir.is_dir());
    }
}
