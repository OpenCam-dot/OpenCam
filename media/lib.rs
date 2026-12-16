//! OpenCam의 영상 작업 모드. 같은 실행 파일 안에 정적으로 연결한 FFmpeg를 한 번만 호출한다.
//! 작업마다 프로세스를 분리해 코덱의 전역 상태, 종료 처리, 취소가 편집 창에 영향을 주지 않게 한다.
use std::ffi::{CString, c_char};
use std::os::windows::process::CommandExt;
use std::process::Command;

const MODE: &str = "--opencam-media";
const GPU: &str = "--opencam-gpu";

unsafe extern "C" {
    fn opencam_media_main(argc: i32, argv: *mut *mut c_char) -> i32;
    fn opencam_gpu_main(path: *const c_char) -> i32;
}

/// GPU 영상은 공유 텍스처로 받고 표준 입력으로는 프레임 수만 받는다.
pub fn gpu_command(path: &std::path::Path) -> std::io::Result<Command> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.creation_flags(0x0800_0000).arg(GPU).arg(path);
    Ok(cmd)
}

/// 실행 파일 옆이나 PATH를 검색하지 않는다. 장치 입력과 네트워크는 빌드에서 제외한다.
pub fn command() -> std::io::Result<Command> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .args([MODE, "-nostdin"])
        .env_remove("FFREPORT");
    Ok(cmd)
}

/// 설정을 읽거나 창과 단축키를 만들기 전에 실행한다.
pub fn run_if_worker() {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_deref() == Some(GPU.as_ref()) {
        let Some(path) = args.next().and_then(|arg| arg.into_string().ok()) else {
            std::process::exit(1);
        };
        let path = CString::new(path).unwrap();
        std::process::exit(unsafe { opencam_gpu_main(path.as_ptr()) });
    }
    if mode.as_deref() != Some(MODE.as_ref()) {
        return;
    }
    let mut storage = vec![b"opencam-media\0".to_vec()];
    for arg in args {
        let Some(text) = arg.to_str() else {
            eprintln!("파일 이름을 UTF-8로 변환할 수 없습니다.");
            std::process::exit(1);
        };
        storage.push(CString::new(text).unwrap().into_bytes_with_nul());
    }
    let mut argv: Vec<*mut c_char> = storage.iter_mut().map(|s| s.as_mut_ptr().cast()).collect();
    let argc = argv.len() as i32;
    argv.push(std::ptr::null_mut());
    // FFmpeg가 인수 배열을 바꿀 수 있으므로 쓰기 가능한 문자열을 종료 때까지 보관한다.
    let status = unsafe { opencam_media_main(argc, argv.as_mut_ptr()) };
    std::process::exit(status);
}
