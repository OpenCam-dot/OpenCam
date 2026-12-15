//! rustc가 링크를 마치면 임시 라이브러리를 지운다. 그 전에 재조립할 때 쓸 것만 복사한다.
use std::{env, fs, io, path::Path, process::Command};

fn copy_file(path: &Path, dir: &Path) -> io::Result<String> {
    let name = path.file_name().unwrap().to_string_lossy();
    let file = dir.join(name.as_ref());
    if file.exists() && fs::read(path)? != fs::read(&file)? {
        return Err(io::Error::other(format!(
            "이름이 같은 라이브러리가 두 개입니다. {name}"
        )));
    }
    fs::copy(path, file)?;
    Ok(format!("lib/{name}"))
}

fn main() -> io::Result<()> {
    let dest = env::var_os("OPENCAM_ASM_OUT").expect("출력 폴더가 필요합니다");
    let dest = Path::new(&dest);
    let dir = dest.join("lib");
    fs::create_dir_all(&dir)?;
    let args: Vec<String> = env::args().skip(1).collect();
    let mut link = vec![String::from("-Llib")];
    let mut it = args.iter();
    let mut objects = 0;
    while let Some(arg) = it.next() {
        let path = Path::new(arg);
        match arg.as_str() {
            "-o" => {
                it.next();
            }
            "-L" => {
                // WebP 등 C 정적 라이브러리는 rustc가 이미 rlib 안에 묶어 둔다.
                let search = it
                    .next()
                    .ok_or_else(|| io::Error::other("라이브러리 폴더 누락"))?;
                for file in fs::read_dir(search)? {
                    let path = file?.path();
                    let name = path.file_name().unwrap().to_string_lossy();
                    if (name.starts_with("libwindows.") && name.ends_with(".a"))
                        || name == "libopencam_media.a"
                        || name == "WebView2Loader.dll.lib"
                    {
                        copy_file(&path, &dir)?;
                    } else if name == "WebView2Loader.dll" {
                        fs::copy(&path, dest.join("WebView2Loader.dll"))?;
                    }
                }
            }
            _ if arg.ends_with(".rcgu.o") => {
                objects += 1;
                link.push(String::from("opencam.o"));
            }
            _ if arg.starts_with('@') => {
                return Err(io::Error::other(
                    "링커 명령이 너무 깁니다. 작업 폴더 경로를 짧게 해 주세요.",
                ));
            }
            _ if path.is_file() => link.push(copy_file(path, &dir)?),
            _ if arg.starts_with('-') => link.push(arg.clone()),
            _ => return Err(io::Error::other(format!("지원하지 않는 링커 인자 {arg}"))),
        }
    }
    if objects != 1 {
        return Err(io::Error::other(format!(
            "코드가 한 묶음이어야 합니다. 실제 묶음 수 {objects}"
        )));
    }
    fs::write(dest.join("link.txt"), link.join("\n") + "\n")?;
    let linker = env::var_os("OPENCAM_ASM_CC").expect("MinGW 컴파일러가 필요합니다");
    let status = Command::new(linker).args(&args).status()?;
    std::process::exit(status.code().unwrap_or(1));
}
