fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        bundle_bridge();
    }
    carry_codex_relay();
    slint_build::compile("ui/app.slint").expect("compile Slint UI");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_mac_notifications();
        cc::Build::new()
            .file("src/video_mac.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("claudex_video_mac");
        println!("cargo:rerun-if-changed=src/video_mac.m");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon();
        // C++/WinRT ships with the Windows SDK. A Developer Shell includes it
        // by default, lightweight MSVC environments may expose only um/.
        let mut toast = cc::Build::new();
        toast
            .cpp(true)
            .file("src/windows_toast.cpp")
            .std("c++20")
            .flag_if_supported("/EHsc")
            .flag_if_supported("/utf-8");
        let compiler = toast.get_compiler();
        let dirs = std::env::var_os("INCLUDE").or_else(|| {
            compiler
                .env()
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("include"))
                .map(|(_, v)| v.clone())
        });
        if let Some(paths) = dirs {
            for path in std::env::split_paths(&paths) {
                if let Some(parent) = path.parent() {
                    let dir = parent.join("cppwinrt");
                    if dir.join("winrt/Windows.UI.Notifications.h").is_file() {
                        toast.include(dir);
                        break;
                    }
                }
            }
        }
        toast.compile("claudex_toast");
        println!("cargo:rerun-if-changed=src/windows_toast.cpp");
        cc::Build::new()
            .cpp(true)
            .file("src/video_windows.cpp")
            .std("c++17")
            .flag_if_supported("/EHsc")
            .compile("claudex_video_windows");
        println!("cargo:rerun-if-changed=src/video_windows.cpp");
    }
    // The iroh/transport native dependencies use libc++_shared.  Declaring it
    // on the top-level cdylib is required so Android's linker loads the APK's
    // bundled runtime before resolving those transitive symbols.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-lib=dylib=c++_shared");
    }
}

/// The relay for Codex is a program of its own, built first and named by
/// CLAUDEX_RELAY. A build without it only lacks that one row in Settings.
fn carry_codex_relay() {
    use std::{env, fs, path::PathBuf};
    println!("cargo:rerun-if-env-changed=CLAUDEX_RELAY");
    let relay = env::var_os("CLAUDEX_RELAY").filter(|path| !path.is_empty());
    let bytes = relay.map_or_else(Vec::new, |path| {
        println!("cargo:rerun-if-changed={}", PathBuf::from(&path).display());
        fs::read(path).expect("read CLAUDEX_RELAY")
    });
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("codex-relay"),
        bytes,
    )
    .expect("write codex-relay");
    // Named after its source (FNV-1a): compilers give the same source new bytes.
    let source = PathBuf::from("../relay-host");
    let mut files: Vec<_> = fs::read_dir(source.join("src"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .chain(["Cargo.toml", "Cargo.lock", "protocol.json"].map(|name| source.join(name)))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    let mut id = 0xcbf2_9ce4_8422_2325_u64;
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        for byte in fs::read(file).expect("read relay source") {
            if byte != b'\r' {
                id = (id ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    println!("cargo:rustc-env=CLAUDEX_RELAY_ID={id:016x}");
}

fn build_mac_notifications() {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=src/mac_notifications.m");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join("mac_notifications.o");
    let archive = out.join("libclaudex_mac_notifications.a");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        _ => panic!("unsupported macOS notification target architecture"),
    };
    let status = Command::new("xcrun")
        .args(["clang", "-fobjc-arc", "-fblocks", "-arch", arch, "-c"])
        .arg("src/mac_notifications.m")
        .arg("-o")
        .arg(&object)
        .status()
        .expect("compile macOS notifications");
    assert!(status.success(), "macOS notification compilation failed");
    let status = Command::new("xcrun")
        .args(["libtool", "-static", "-o"])
        .arg(&archive)
        .arg(&object)
        .status()
        .expect("archive macOS notifications");
    assert!(status.success(), "macOS notification archive failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=claudex_mac_notifications");
    println!("cargo:rustc-link-lib=framework=UserNotifications");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=QuartzCore");
    println!("cargo:rustc-link-lib=framework=ImageIO");
}

/// What Windows shows of the file in its properties, and updates are told by.
fn version_resource(version: &str) -> String {
    let numbers = version.replace('.', ",");
    let text: String = [
        ("CompanyName", "RiseOn"),
        ("FileDescription", "Claudex"),
        ("FileVersion", version),
        ("OriginalFilename", "Claudex.exe"),
        ("ProductName", "Claudex"),
        ("ProductVersion", version),
    ]
    .map(|(name, value)| format!("VALUE \"{name}\", \"{value}\\0\"\n"))
    .concat();
    format!(
        "1 VERSIONINFO\nFILEVERSION {numbers},0\nPRODUCTVERSION {numbers},0\nFILEOS 0x40004\n\
         FILETYPE 1\nBEGIN\nBLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904B0\"\nBEGIN\n{text}END\nEND\n\
         BLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x409, 1200\nEND\nEND\n"
    )
}

fn embed_windows_icon() {
    use std::{env, fs, path::PathBuf, process::Command};

    let icon =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../assets/claudex.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let icon = icon.canonicalize().expect("assets/claudex.ico is required");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = out.join("claudex-icon.rc");
    // Resource compilers accept absolute paths; normalize separators so RC's
    // quoted-string escape rules cannot alter a Windows path.
    let icon_path = icon.to_string_lossy();
    let icon_path = icon_path
        .strip_prefix(r"\\?\")
        .unwrap_or(&icon_path)
        .replace('\\', "/");
    // The segment heap hands freed memory back sooner than the default heap.
    println!("cargo:rerun-if-changed=windows.manifest");
    let manifest = out.join("claudex.manifest");
    fs::copy("windows.manifest", &manifest).expect("copy windows.manifest");
    let manifest = manifest.to_string_lossy().replace('\\', "/");
    fs::write(
        &resource,
        format!(
            "1 ICON \"{icon_path}\"\n1 24 \"{manifest}\"\n{}",
            version_resource(&env::var("CARGO_PKG_VERSION").unwrap())
        ),
    )
    .expect("write icon resource");

    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "arm64",
            Ok("x86") => "x86",
            _ => "x64",
        };
        let mut compiler = PathBuf::from("rc.exe");
        if Command::new(&compiler).arg("/?").output().is_err() {
            let sdk = env::var_os("WindowsSdkDir")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(env::var_os("ProgramFiles(x86)").expect("Windows SDK location"))
                        .join("Windows Kits/10")
                });
            let mut versions: Vec<_> = fs::read_dir(sdk.join("bin"))
                .expect("Windows SDK bin directory")
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.join(arch).join("rc.exe").is_file())
                .collect();
            versions.sort();
            compiler = versions
                .last()
                .expect("Windows SDK rc.exe is required")
                .join(arch)
                .join("rc.exe");
        }
        let compiled = out.join("claudex-icon.res");
        let status = Command::new(compiler)
            .arg("/nologo")
            .arg("/fo")
            .arg(&compiled)
            .arg(&resource)
            .status()
            .expect("run Windows resource compiler");
        assert!(status.success(), "Windows icon resource compilation failed");
        println!(
            "cargo:rustc-link-arg-bin=claudex-native-ui={}",
            compiled.display()
        );
    } else {
        let compiled = out.join("claudex-icon.o");
        let status = Command::new("windres")
            .arg(&resource)
            .arg(&compiled)
            .status()
            .expect("windres is required for Windows GNU builds");
        assert!(status.success(), "Windows icon resource compilation failed");
        println!(
            "cargo:rustc-link-arg-bin=claudex-native-ui={}",
            compiled.display()
        );
    }
}

// The same closed list is used by the Mac snapshot. Exclude development files,
// credentials, installed state and any local plugin configuration.
fn bundle_bridge() {
    use std::{env, fs, path::Path};
    let root = [
        Path::new("../../integrations"),
        Path::new("../integrations"),
    ]
    .into_iter()
    .find(|root| root.join("bridge-claude-codex/package.json").is_file())
    .expect("Claudex bridge sources");
    let mut source = String::from("&[\n");
    println!("cargo:rerun-if-changed=tools/bridge-files.txt");
    for name in include_str!("tools/bridge-files.txt").lines() {
        assert!(
            name.split('/')
                .all(|s| !matches!(s, "" | "." | "..") && !s.contains([':', '\\']))
        );
        let path = root.join(name);
        let real = path.canonicalize().expect("bridge runtime file");
        assert!(real.starts_with(root.canonicalize().unwrap()) && real.is_file());
        println!("cargo:rerun-if-changed={}", path.display());
        let relative = name.strip_prefix("bridge-claude-codex/").unwrap_or(name);
        source.push_str(&format!(
            "({relative:?}, include_bytes!({real:?}) as &[u8]),\n"
        ));
    }
    source.push(']');
    let out = env::var_os("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("claudex_bridge.rs"), source).unwrap();
}
