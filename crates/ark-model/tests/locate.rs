//! Finding a vendor CLI where its own installer puts it, when the runtime's `PATH` is the short
//! one a service manager gives. One test, so no other test reads the changed environment.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use ark_model::cli::Cli;

#[test]
fn opencode_is_found_in_its_own_folder_with_a_short_path() {
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join(".opencode").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let program = bin.join("opencode");
    std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::remove_var("ARK_OPENCODE_BIN");
    std::env::set_var("HOME", home.path());
    std::env::set_var("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    assert_eq!(Cli::Opencode.locate(), Some(program));
    assert_eq!(
        Cli::Codex.locate().filter(|p| p.starts_with(home.path())),
        None
    );
}
