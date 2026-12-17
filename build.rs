use std::process::Command;
fn main() {
    println!("cargo:rerun-if-changed=ui/desktop.cpp");
    println!("cargo:rerun-if-changed=tests/dav_trust.cpp");
    println!("cargo:rerun-if-changed=ui/contacts.inc");
    println!("cargo:rerun-if-changed=ui/agenda.inc");
    println!("cargo:rerun-if-changed=ui/rich.inc");
    println!("cargo:rerun-if-changed=ui/rules.inc");
    println!("cargo:rerun-if-changed=ui/preferences.inc");
    println!("cargo:rerun-if-changed=ui/saved.inc");
    println!("cargo:rerun-if-changed=ui/feeds.inc");
    println!("cargo:rerun-if-changed=ui/oauth.inc");
    println!("cargo:rerun-if-changed=ui/google.inc");
    println!("cargo:rerun-if-changed=ui/google_http.inc");
    println!("cargo:rerun-if-changed=ui/accounts.inc");
    println!("cargo:rerun-if-changed=ui/mailbox.inc");
    println!("cargo:rerun-if-changed=ui/providers.inc");
    println!("cargo:rerun-if-changed=ui/dav_transport.inc");
    println!("cargo:rerun-if-changed=ui/dav_discovery.inc");
    println!("cargo:rerun-if-changed=ui/dav.inc");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "Qt5PrintSupport", "Qt5Network", "Qt5DBus"])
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
        .file("tests/dav_trust.cpp")
        .file("ui/desktop.cpp");
    for flag in String::from_utf8(flags.stdout).unwrap().split_whitespace() {
        build.flag(flag);
    }
    build.compile("desktop");
    for lib in [
        "Qt5Network",
        "Qt5DBus",
        "Qt5PrintSupport",
        "Qt5Widgets",
        "Qt5Gui",
        "Qt5Core",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
