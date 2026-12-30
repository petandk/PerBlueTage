//! "Move to a safe folder": copies the program to the user's own Programs folder.
//! A running program cannot delete itself, so the new copy removes the old file.

use std::path::{Path, PathBuf};

pub fn target() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(base.join("Programs").join("PerBlueTage").join("PerBlueTage.exe"))
}

pub fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

pub fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::copy(from, to).map(|_| ())
}

/// Deletes the original, but only if it is an identical copy of this program.
pub fn remove_old(old: &Path, current: &Path) -> bool {
    let identical = || Some(std::fs::read(old).ok()? == std::fs::read(current).ok()?);
    if same(old, current) || identical() != Some(true) {
        return false;
    }
    std::fs::remove_file(old).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_removes_identical_copies() {
        let dir = std::env::temp_dir().join(format!("perbluetage-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.exe"), dir.join("sub").join("b.exe"));
        std::fs::write(&a, "program").unwrap();
        copy(&a, &b).unwrap();
        assert!(!remove_old(&b, &b));
        std::fs::write(&a, "something else").unwrap();
        assert!(!remove_old(&a, &b));
        std::fs::write(&a, "program").unwrap();
        assert!(remove_old(&a, &b));
        assert!(!a.exists() && b.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
