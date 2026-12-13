//! Link the Windows import libraries and application icon, and set the app version.

use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let vendor = root.join("vendor/mingw-import-libs");
    assert!(vendor.is_dir(), "Missing vendor/mingw-import-libs");
    println!("cargo:rustc-link-search=native={}", vendor.display());

    // The checked-in COFF resource object embeds the application manifest for
    // GNU builds. For MSVC development builds, merge the source manifest as a
    // linker input so Common Controls v6 is selected at process startup too.
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc {
        let manifest = root.join("assets/app.manifest");
        println!("cargo:rustc-link-arg-bin=x-battery=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=x-battery=/MANIFESTINPUT:{}", manifest.display());
    } else {
        // app.o embeds the application manifest along with icons and version
        // resources. MSVC must omit it or its stale manifest overrides the
        // separate Common-Controls-v6 manifest input above.
        // 仅链接到主程序 x-battery，避免无窗口启动器 x-battery-startup 重复携带图标与清单资源。
        assert!(root.join("assets/tray.ico").is_file(), "Missing assets/tray.ico");
        let icon = root.join("assets/app.o");
        assert!(icon.is_file(), "Missing assets/app.o");
        println!("cargo:rustc-link-arg-bin=x-battery={}", icon.display());
    }

    let version = std::env::var("ROG_BUILD_VERSION")
        .ok().filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    println!("cargo:rustc-env=ROG_APP_VERSION={}", version.trim());
    println!("cargo:rerun-if-env-changed=ROG_BUILD_VERSION");
    println!("cargo:rerun-if-env-changed=R_BATTERY_FEEDBACK_URL");
    for path in ["build.rs", "Cargo.toml", "vendor/mingw-import-libs", "assets/app.o", "assets/app.rc", "assets/app.manifest", "assets/tray.ico"] {
        println!("cargo:rerun-if-changed={path}");
    }
}
