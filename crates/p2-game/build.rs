use std::path::{Path, PathBuf};

fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:67108864");
    }
    println!("cargo:rustc-env=P2_COMMIT={}", commit());
    let Some(profile_dir) = std::env::var_os("OUT_DIR").map(PathBuf::from).and_then(|out| Some(out.ancestors().nth(3)?.to_path_buf())) else { return };
    copy_dlls(&profile_dir);
    let modern = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script/P2Modern/P2Modern.u");
    println!("cargo:rerun-if-changed={}", modern.display());
    if modern.is_file() {
        copy_if_newer(&modern, &profile_dir.join("Packages").join("P2Modern.u"));
    }
}

fn copy_dlls(profile_dir: &Path) {
    let deps = profile_dir.join("deps");
    let mut found = Vec::new();
    found.extend(dlls_named(&deps, "bevy_dylib-"));
    if let Some(std_dir) = std_dll_dir() {
        found.extend(dlls_named(&std_dir, "std-"));
    }
    if !found.iter().any(|dll| file_name_starts(dll, "bevy_dylib-")) {
        println!("cargo:rerun-if-changed={}", deps.join("bevy_dylib-").display());
        println!("cargo:warning=bevy_dylib is not built yet: build once more to place it beside the exe");
    }
    for dll in found {
        println!("cargo:rerun-if-changed={}", dll.display());
        if let Some(name) = dll.file_name() {
            copy_if_newer(&dll, &profile_dir.join(name));
        }
    }
}

fn copy_if_newer(from: &Path, to: &Path) {
    let stale = std::fs::metadata(to).and_then(|to| to.modified()).ok() < std::fs::metadata(from).and_then(|from| from.modified()).ok();
    if !stale {
        return;
    }
    if let Err(error) = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::copy(from, to)) {
        println!("cargo:warning=could not copy {}: {error}", from.display());
    }
}

fn commit() -> String {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let mut watched = vec!["HEAD".to_owned(), "packed-refs".to_owned()];
    watched.extend(git(&["symbolic-ref", "-q", "HEAD"]));
    for name in watched {
        if let Some(path) = git(&["rev-parse", "--git-path", &name])
            && let Some(watch) = revision_watch(&name, Path::new(&path))
        {
            println!("cargo:rerun-if-changed={}", watch.display());
        }
    }
    git(&["rev-parse", "--short=8", "HEAD"]).unwrap_or_else(|| "unknown".to_owned())
}

fn revision_watch<'a>(name: &str, path: &'a Path) -> Option<&'a Path> {
    if path.is_file() {
        return Some(path);
    }
    // A commit on a packed branch creates a loose ref without touching HEAD or packed-refs.
    if name.starts_with("refs/") {
        return path.parent()?.ancestors().find(|dir| dir.is_dir());
    }
    None
}

#[cfg(test)]
#[path = "../p2-tests/unit/p2-game/build.rs"]
mod tests;

fn std_dll_dir() -> Option<PathBuf> {
    let rustc = std::env::var_os("RUSTC")?;
    let sysroot = std::process::Command::new(rustc).args(["--print", "sysroot"]).output().ok()?;
    let target = std::env::var("TARGET").ok()?;
    Some(PathBuf::from(String::from_utf8(sysroot.stdout).ok()?.trim()).join("lib").join("rustlib").join(target).join("lib"))
}

fn dlls_named(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| file_name_starts(path, prefix) && path.extension().is_some_and(|extension| extension == "dll"))
        .collect()
}

fn file_name_starts(path: &Path, prefix: &str) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with(prefix))
}
