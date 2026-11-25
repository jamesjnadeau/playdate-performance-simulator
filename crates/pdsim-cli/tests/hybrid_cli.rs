//! `--lua-only` / `--c-only` and the hybrid summary line.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn pdsim(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pdsim"))
        .arg("run")
        .args(args)
        .current_dir(root())
        .output()
        .unwrap()
}

/// True when the hybrid example can run here (built ELF, SDK, C support).
fn hybrid_ready() -> bool {
    if !cfg!(any(feature = "c-games", feature = "thumb")) {
        eprintln!("no C backend built in; skipping");
        return false;
    }
    if !root().join("examples/hybrid-echo/Source/pdex.elf").exists()
        || pdsim_device::Device::sdk_from_env().is_none()
    {
        eprintln!("examples/hybrid-echo/Source/pdex.elf or PLAYDATE_SDK_PATH missing; skipping");
        return false;
    }
    true
}

#[test]
fn lua_only_and_c_only_conflict() {
    let out = pdsim(&["examples/lua-stress", "--lua-only", "--c-only"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot be used with"));
}

#[test]
fn help_lists_both_flags() {
    let out = pdsim(&["--help"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("--lua-only") && text.contains("--c-only"), "{text}");
}

#[test]
fn hybrid_summary_names_both_files() {
    if !hybrid_ready() {
        return;
    }
    let out = pdsim(&["examples/hybrid-echo", "--frames", "3", "--no-profile"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("Hybrid game "), "{err}");
    let first = err.lines().next().unwrap();
    assert!(
        first.contains("main.lua + ") && first.contains("pdex.elf"),
        "{err}"
    );
}

#[test]
fn lua_only_runs_hybrid_folder_without_c_functions() {
    if !hybrid_ready() {
        return;
    }
    // The example's main.lua calls c_echo_int at load, which --lua-only
    // never registers, so the run fails naming the missing function.
    let out = pdsim(&[
        "examples/hybrid-echo",
        "--lua-only",
        "--frames",
        "3",
        "--no-profile",
    ]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("c_echo_int"), "{err}");
    assert!(!err.contains("Hybrid game"), "{err}");
}

#[test]
fn c_only_on_hybrid_folder_needs_an_update_callback() {
    if !hybrid_ready() {
        return;
    }
    let out = pdsim(&[
        "examples/hybrid-echo",
        "--c-only",
        "--frames",
        "3",
        "--no-profile",
    ]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("did not call setUpdateCallback"), "{err}");
}
