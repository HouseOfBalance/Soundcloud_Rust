use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let assets_dir = manifest_dir.join("assets");
    let rc_path = assets_dir.join("app.rc");
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "msvc" {
        let res_path = out_dir.join("motly_app_res.res");
        let status = Command::new("rc.exe")
            .arg("/nologo")
            .arg("/i")
            .arg(&assets_dir)
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bin=motly-scl={}", res_path.display());
            }
            Ok(s) => {
                panic!("rc.exe failed with exit code {:?} while embedding app.rc", s.code());
            }
            Err(e) => {
                panic!("failed to launch 'rc.exe' (Windows SDK) to embed app.rc: {e}");
            }
        }
        return;
    }

    let obj_path = out_dir.join("motly_app_res.o");
    let windres = if target_env == "gnu" {
        if Command::new("x86_64-w64-mingw32-windres")
            .arg("--version")
            .output()
            .is_ok()
        {
            "x86_64-w64-mingw32-windres"
        } else {
            "windres"
        }
    } else {
        "windres"
    };

    // Use `.current_dir(&assets_dir)` (UTF-16 `CreateProcessW` on Windows) with relative
    // `"app.rc"` and `"--use-temp-file"` so checkouts under non-ASCII paths (e.g.
    // `C:\Users\TRẦN VĂN HƯNG\...`) never fail MinGW `windres` ANSI `_popen` preprocessing.
    let windres_out = if obj_path.as_os_str().is_ascii() {
        obj_path.clone()
    } else if let Ok(rel) = obj_path.strip_prefix(&manifest_dir) {
        PathBuf::from("..").join(rel)
    } else if let Some(rel) = manifest_dir
        .parent()
        .and_then(|parent| obj_path.strip_prefix(parent).ok())
    {
        PathBuf::from("..").join("..").join(rel)
    } else {
        obj_path.clone()
    };

    let status = Command::new(windres)
        .current_dir(&assets_dir)
        .arg("--use-temp-file")
        .arg("-I")
        .arg(".")
        .arg("app.rc")
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&windres_out)
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bin=motly-scl={}", obj_path.display());
        }
        Ok(s) => {
            panic!("windres failed with exit code {:?} while embedding icon.ico", s.code());
        }
        Err(e) => {
            panic!("failed to launch '{windres}' to embed icon.ico: {e}");
        }
    }
}
