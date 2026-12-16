use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src-tauri/target/media/out");
    let archive = match std::env::var("TARGET").unwrap().as_str() {
        "x86_64-pc-windows-msvc" => "opencam_media.lib",
        "x86_64-pc-windows-gnu" | "x86_64-pc-windows-gnullvm" => "libopencam_media.a",
        _ => panic!("이 실험판의 내장 코덱은 Windows x64용입니다."),
    };
    let lib = dir.join(archive);
    assert!(
        lib.is_file(),
        "저장소에서 npm run media:build로 정적 코덱을 먼저 준비해 주세요."
    );
    println!("cargo:rerun-if-changed={}", lib.display());
    println!("cargo:rerun-if-changed=gpu.cpp");
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static:-bundle=opencam_media");
    for lib in [
        "ole32", "user32", "gdi32", "uuid", "bcrypt", "psapi", "shell32", "advapi32", "oleaut32",
        "d3d11",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
