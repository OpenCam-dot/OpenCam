//! 사용자가 보았던 파일인지 확인한 뒤 그 파일만 지우거나 이름을 바꾼다.
use crate::{CmdResult, err, export};
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FileDispositionInfo, FileRenameInfo, SetFileInformationByHandle,
};

fn checked(path: &Path, version: &str, to_bin: bool) -> CmdResult<File> {
    let mut options = File::options();
    if to_bin {
        // 휴지통에 넣을 때만 Windows가 직접 옮길 수 있게 한다.
        options.access_mode(FILE_READ_ATTRIBUTES.0).share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0);
    } else {
        options.access_mode((FILE_READ_ATTRIBUTES | DELETE).0).share_mode(FILE_SHARE_READ.0);
    }
    let file = options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).map_err(err)?;
    if version.is_empty() || export::media_version(&file).map_err(err)? != version {
        return Err("파일이 바뀌었거나 원본을 확인할 수 없습니다. 목록을 새로 고친 뒤 다시 확인해 주세요".into());
    }
    Ok(file)
}

pub fn delete(path: &Path, version: &str, to_bin: bool, recycle: impl FnOnce(&str) -> CmdResult<()>) -> CmdResult<()> {
    let file = checked(path, version, to_bin)?;
    if to_bin {
        return recycle(path.to_str().ok_or("파일 경로를 읽을 수 없습니다")?);
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    }
    .map_err(err)
}

pub fn rename(old: &Path, new: &Path, version: &str) -> CmdResult<String> {
    let file = checked(old, version, false)?;
    // 새 이름 뒤까지 들어갈 정렬된 공간을 마련한다. 기존 파일을 교체하는 옵션은 켜지 않는다.
    let name: Vec<u16> = new.as_os_str().encode_wide().collect();
    let bytes = std::mem::size_of_val(name.as_slice());
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    let mut buf = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (&raw mut (*info).FileName).cast::<u16>(), name.len());
        SetFileInformationByHandle(HANDLE(file.as_raw_handle()), FileRenameInfo, info.cast(), size as u32)
    }
    .map_err(|e| if new.exists() { "같은 이름의 파일이 이미 있습니다".into() } else { err(e) })?;
    // 긴 이름으로 바꿨을 때 파일 번호도 달라질 수 있다. 확인한 파일을 계속 사용한다.
    Ok(export::media_version(&file).unwrap_or_else(|_| version.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mutex, read_media_files, rename_project_file};
    use std::fs;

    #[test]
    fn saved_file_key_keeps_the_drive_and_falls_back_to_the_full_version() {
        let mut p = crate::project::Project::default();
        p.mark_saved(0, ["1-2-3|123:Some(456)".into(), "123:None:Some(456)".into()]);
        assert!(p.is_saved_file("1-2-3|1000:Some(456)"));
        assert!(!p.is_saved_file("2-2-3|123:Some(456)"));
        assert!(!p.is_saved_file("1-3-3|123:Some(456)"));
        assert!(!p.is_saved_file("1-2-4|123:Some(456)"));
        assert!(p.is_saved_file("123:None:Some(456)"));
        assert!(!p.is_saved_file("123:None:Some(457)"));
        assert!(!p.is_saved_file(""));
        p.renamed_file("1-2-3|123:Some(456)", "1-2-4|123:Some(456)");
        assert!(!p.is_saved_file("1-2-3|123:Some(456)"));
        assert!(p.is_saved_file("1-2-4|123:Some(456)"));
        assert!(!p.dirty);
    }

    #[test]
    fn saved_file_is_protected_after_a_timestamp_change_but_a_stale_list_is_rejected() {
        let dir = std::env::temp_dir().join(format!("opencam_수정시각_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("작업.png");
        let other = dir.join("다른 작업.png");
        fs::write(&path, b"original").unwrap();
        fs::write(&other, b"original").unwrap();
        let mut p = crate::project::Project::default();
        p.mark_saved(p.revision, [export::media_version_at(&path).unwrap()]);
        let later = fs::metadata(&path).unwrap().modified().unwrap() + std::time::Duration::from_secs(2);
        let touch = |file: &Path| File::options().write(true).open(file).unwrap().set_modified(later).unwrap();
        touch(&other);
        let unrelated = export::media_version_at(&other).unwrap();
        p.deleting_file(&unrelated);
        delete(&other, &unrelated, false, |_| unreachable!()).unwrap();
        assert!(!p.dirty);

        let listed = || read_media_files(dir.to_string_lossy().into()).unwrap().pop().unwrap().version.unwrap();
        let old = listed();
        touch(&path);
        assert!(delete(&path, &old, false, |_| unreachable!()).is_err());
        assert!(rename(&path, &other, &old).is_err());
        let current = listed();
        assert_ne!(old, current);
        let recognized = p.is_saved_file(&current);
        p.deleting_file(&current);
        delete(&path, &current, false, |_| unreachable!()).unwrap();
        fs::remove_dir(dir).unwrap();
        assert!(recognized && p.dirty);
    }

    #[test]
    fn deleting_a_renamed_part_of_the_current_save_marks_the_project_unsaved() {
        let dir = std::env::temp_dir().join(format!("opencam_저장본_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut p = crate::project::Project::default();
        p.load(vec![crate::frame::Frame::from_rgba(1, 1, &[1, 2, 3, 255], 100)]);
        let versions = ["첫 장.png", "둘째 장.png", "다른 작업.png"].map(|name| {
            let path = dir.join(name);
            fs::write(&path, b"same").unwrap();
            export::media_version_at(&path).unwrap()
        });
        let revision = p.revision;
        p.mark_saved(revision, versions[..2].iter().cloned());
        p.deleting_file(&versions[2]);
        assert!(!p.dirty);
        let src = dir.join("둘째 장.png");
        let dest = dir.join("새 이름.png");
        let renamed = rename(&src, &dest, &versions[1]).unwrap();
        p.renamed_file(&versions[1], &renamed);
        let files = read_media_files(dir.to_string_lossy().into()).unwrap();
        let token = files.iter().find(|e| e.name == "새 이름.png").unwrap().version.as_deref().unwrap();
        assert!(p.is_saved_file(token));
        p.deleting_file(token);
        delete(&dest, token, false, |_| unreachable!()).unwrap();
        assert!(p.dirty && !dest.exists());
        p.mark_saved(revision, [versions[2].clone()]);
        p.deleting_file(&versions[0]);
        assert!(!p.dirty);
        p.set_delay(&[0], 150);
        p.mark_saved(revision, [versions[0].clone()]);
        assert!(p.dirty && !p.is_saved_file(&versions[0]));
        p.load(vec![]);
        assert!(!p.is_saved_file(&versions[2]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_never_replaces_a_distinct_name_with_the_same_lowercase() {
        let dir = std::env::temp_dir().join(format!("opencam_서로다른이름_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for (first, second) in [("자료-K.png", "자료-K.png"), ("안내-İ.png", "안내-i\u{0307}.png")] {
            let (old, dest) = (dir.join(first), dir.join(second));
            fs::write(&old, b"first").unwrap();
            File::create_new(&dest).unwrap();
            fs::write(&dest, b"second").unwrap();
            let token = export::media_version_at(&old).unwrap();
            let result = rename_project_file(&Mutex::default(), old.to_string_lossy().into(), second.into(), token);
            assert!(result.is_err());
            assert_eq!(fs::read(old).unwrap(), b"first");
            assert_eq!(fs::read(dest).unwrap(), b"second");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recycle_can_move_the_checked_file_and_errors_leave_it_in_place() {
        let dir = std::env::temp_dir().join(format!("opencam_휴지통_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("그림.png");
        let bin = dir.join("옮긴 그림.png");
        fs::write(&path, b"first").unwrap();
        let token = export::media_version_at(&path).unwrap();
        assert!(delete(&path, &token, true, |_| Err("취소".into())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"first");
        delete(&path, &token, true, |checked| fs::rename(checked, &bin).map_err(err)).unwrap();
        assert_eq!(fs::read(&bin).unwrap(), b"first");
        assert!(!path.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_list_cannot_delete_recycle_or_rename_a_replacement() {
        let dir = std::env::temp_dir().join(format!("opencam_삭제대상_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("목록.png");
        fs::write(&path, b"aaa").unwrap();
        let entry = read_media_files(dir.to_string_lossy().into()).unwrap().pop().unwrap();
        let token = entry.version.unwrap();
        let time = fs::metadata(&path).unwrap().modified().unwrap();
        let old = dir.join("원본.png");
        fs::rename(&path, &old).unwrap();
        fs::write(&path, b"bbb").unwrap();
        File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
        for to_bin in [true, false] {
            assert!(delete(&path, &token, to_bin, |_| panic!("다른 파일을 휴지통으로 보냄")).is_err());
        }
        assert!(rename_project_file(&Mutex::default(), entry.path, "새 이름".into(), token).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"bbb");
        assert_eq!(fs::read(&old).unwrap(), b"aaa");
        let updated = export::media_version_at(&path).unwrap();
        fs::write(&path, b"edited").unwrap();
        assert!(delete(&path, &updated, false, |_| unreachable!()).is_err());
        let current = export::media_version_at(&path).unwrap();
        delete(&path, &current, false, |_| unreachable!()).unwrap();
        assert!(!path.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
