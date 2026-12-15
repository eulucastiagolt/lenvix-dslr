use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/lenvix.ico");
    println!("cargo:rerun-if-changed=packaging/windows/lenvix.rc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let source = "packaging/windows/lenvix.rc";
    let (resource, status) = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let file = out.join("lenvix.res");
        let status = Command::new("rc.exe")
            .args(["/nologo", "/fo"])
            .arg(&file)
            .arg(source)
            .status();
        (file, status)
    } else {
        let file = out.join("lenvix-icon.o");
        let status = Command::new("windres")
            .args(["-I", ".", "-i", source, "-O", "coff", "-o"])
            .arg(&file)
            .status();
        (file, status)
    };
    assert!(status.expect("Windows resource compiler").success());
    println!("cargo:rustc-link-arg-bin=lenvix={}", resource.display());
}
