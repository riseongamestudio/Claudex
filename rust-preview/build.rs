use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/cockdex.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version
        .split('.')
        .map(|part| part.parse::<u16>().unwrap().to_string())
        .collect::<Vec<_>>()
        .join(",");
    fs::copy("assets/cockdex.ico", out.join("Cockdex.ico")).expect("Cockdex icon");
    let rc = format!(
        r#"
1 ICON "Cockdex.ico"
1 VERSIONINFO
 FILEVERSION {numbers},0
 PRODUCTVERSION {numbers},0
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0
 FILEOS 0x40004L
 FILETYPE 1
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904b0"
  BEGIN
   VALUE "FileDescription", "Cockdex\0"
   VALUE "FileVersion", "{version}\0"
   VALUE "OriginalFilename", "Cockdex.exe\0"
   VALUE "ProductName", "Cockdex\0"
   VALUE "ProductVersion", "{version}\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x409, 1200
 END
END
"#
    );
    fs::write(out.join("Cockdex.rc"), rc).unwrap();
    let status = Command::new("rc.exe")
        .current_dir(&out)
        .args(["/nologo", "/fo", "Cockdex.res", "Cockdex.rc"])
        .status()
        .expect("Windows SDK rc.exe must be on PATH");
    assert!(status.success(), "Windows resource compilation failed");
    println!(
        "cargo:rustc-link-arg-bin=cockdex-preview={}",
        out.join("Cockdex.res").display()
    );
}
