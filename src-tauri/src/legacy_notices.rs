//! 구버전 설치판의 문서만 정리한다. 수정되거나 사용 중인 파일은 그대로 둔다.
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
};

// v0.2.8의 각 파일을 LF와 CRLF로 저장했을 때의 SHA-256. 파일 이름만으로 지우지 않는다.
const ORIGINALS: [(&str, &str, &str); 4] = [
    (
        "LICENSE.txt",
        "e57f1c320b8cf8798a7d2ff83a6f9e06a33a03585f6e065fea97f1d86db84052",
        "bfde1fd94c3b17b89fbbfa6321660c8284f631bf126db1e0a32c897944a842db",
    ),
    (
        "THIRD_PARTY_LICENSES.txt",
        "38c12ecfebdd5152ab4dac31a79868f5fe8f57cfb7c6447432b2f55f4fb1d5fe",
        "136761c135bd5d5cde673e829edcea2f2a5b1d8319259d4f178fe25be1b5731d",
    ),
    (
        "THIRD_PARTY_NOTICES.md",
        "177e784ee6f4efdbc59dddd351541c46fac8a872aea6cb5cef366b6e951382aa",
        "86eaba5ccdd34e167021054aa8248d37e683a4cb453758c7402acbf5a54b969d",
    ),
    (
        "LICENSE-ESPCN.txt",
        "c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4",
        "1eb85fc97224598dad1852b5d6483bbcf0aa8608790dcc657a5a2a761ae9c8c6",
    ),
];

pub fn after_install() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("uninstall.exe").is_file()
        && dir.join("README.txt").is_file()
    {
        for (name, lf, crlf) in ORIGINALS {
            let _ = remove_original(&dir.join(name), lf, crlf);
        }
    }
}

fn remove_original(path: &Path, lf: &str, crlf: &str) -> std::io::Result<()> {
    let mut file = File::options()
        .access_mode((FILE_GENERIC_READ | DELETE).0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || meta.len() > 1_411_124 {
        return Ok(());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut bytes)?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    if hash == lf || hash == crlf {
        // 검사한 파일을 연 채로 바로 그 파일만 지운다. 경로가 바뀌어도 다른 파일에 손대지 않는다.
        let info = FILE_DISPOSITION_INFO { DeleteFile: true.into() };
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                (&raw const info).cast(),
                std::mem::size_of_val(&info) as u32,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_license_must_match_exactly() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("opencam-notices-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let (name, lf, crlf) = ORIGINALS[0];
        let path = dir.join(name);
        let text = include_str!("../../LICENSE").replace("\r\n", "\n");
        for original in [&text, &text.replace('\n', "\r\n")] {
            std::fs::write(&path, original)?;
            remove_original(&path, lf, crlf)?;
            assert!(!path.exists());
        }
        let mut edited = text.into_bytes();
        edited[0] ^= 1;
        std::fs::write(&path, &edited)?;
        remove_original(&path, lf, crlf)?;
        assert_eq!(std::fs::read(&path)?, edited);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)
    }
}
