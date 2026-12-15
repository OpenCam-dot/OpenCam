fn main() {
    println!("cargo:rerun-if-changed=../scripts/readme.mjs");
    let status = std::process::Command::new("node")
        .arg("../scripts/readme.mjs")
        .arg(std::env::var_os("OUT_DIR").unwrap())
        .status()
        .expect("배포 문서를 만들려면 Node.js가 필요합니다.");
    assert!(status.success(), "배포 문서를 만들지 못했습니다.");
    tauri_build::build()
}
