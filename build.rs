use std::process::Command;
fn main() {
    println!("cargo:rerun-if-changed=ui/desktop.cpp");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "Qt5Widgets"])
        .output()
        .expect("Instala pkg-config");
    assert!(
        flags.status.success(),
        "Instala qtbase5-dev para compilar Rustbird"
    );
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .pic(true)
        .file("ui/desktop.cpp");
    for flag in String::from_utf8(flags.stdout).unwrap().split_whitespace() {
        build.flag(flag);
    }
    build.compile("desktop");
    for lib in ["Qt5Widgets", "Qt5Gui", "Qt5Core"] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
