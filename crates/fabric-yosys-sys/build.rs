use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct YosysArchive {
    path: String,
    url: String,
    sha256: String,
}

#[derive(Deserialize)]
struct YosysSourceLock {
    format: String,
    version: String,
    commit: String,
    source_date_epoch: u64,
    components: Vec<String>,
    archives: Vec<YosysArchive>,
}

fn sha256_file(path: &Path) -> String {
    let mut file = fs::File::open(path).expect("open archive for sha256");
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).expect("read archive");
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    format!("{:x}", hasher.finalize())
}

fn cache_root() -> PathBuf {
    if let Ok(dir) = env::var("COMPUTWIN_NATIVE_CACHE_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(xdg) = env::var("XDG_CACHE_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("computwin/native-deps");
        }
    }
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".cache/computwin/native-deps");
        }
    }
    PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("native-deps")
}

fn fetch_archive(entry: &YosysArchive, archive: &Path) {
    if archive.exists() {
        let actual = sha256_file(archive);
        assert_eq!(
            actual,
            entry.sha256,
            "cached Yosys archive checksum mismatch for {} at {}",
            entry.path,
            archive.display()
        );
        return;
    }
    if let Some(parent) = archive.parent() {
        fs::create_dir_all(parent).expect("create archive cache dir");
    }
    let tmp = archive.with_extension("download");
    let status = Command::new("curl")
        .args(["-fsSL", "-o"])
        .arg(&tmp)
        .arg(&entry.url)
        .status()
        .expect("spawn curl to download pinned Yosys source archive");
    assert!(status.success(), "failed to download {}", entry.url);
    let actual = sha256_file(&tmp);
    if actual != entry.sha256 {
        let _ = fs::remove_file(&tmp);
        panic!(
            "Yosys archive checksum mismatch for {}: expected {}, got {actual}",
            entry.path, entry.sha256
        );
    }
    fs::rename(&tmp, archive).expect("move verified Yosys archive into cache");
}

fn unpack_strip_one(archive: &Path, destination: &Path) {
    fs::create_dir_all(destination).expect("create extract destination");
    let gz = fs::File::open(archive).expect("open verified archive");
    let dec = flate2::read::GzDecoder::new(gz);
    let mut tar = tar::Archive::new(dec);
    for entry in tar.entries().expect("read tar entries") {
        let mut entry = entry.expect("tar entry");
        let path = entry.path().expect("tar entry path").into_owned();
        let mut comps = path.components();
        let _first = comps.next();
        let rel: PathBuf = comps.collect();
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = destination.join(&rel);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&target).expect("create extracted dir");
        } else if entry.header().entry_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("create extracted parent dir");
            }
            entry.unpack(&target).expect("unpack file");
        }
    }
}

fn collect_static_archives(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_static_archives(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("a") {
            out.push(path);
        }
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let lock_path = manifest_dir.join("../../tools/verilog/yosys-source.json");
    println!("cargo:rerun-if-changed={}", lock_path.display());
    println!("cargo:rerun-if-env-changed=COMPUTWIN_NATIVE_CACHE_DIR");

    let lock_bytes = fs::read(&lock_path).expect("read tools/verilog/yosys-source.json");
    let lock_digest = format!("{:x}", Sha256::digest(&lock_bytes));
    let lock: YosysSourceLock =
        serde_json::from_slice(&lock_bytes).expect("parse yosys-source.json");
    assert_eq!(
        lock.format, "computwin.yosys-source.v1",
        "unsupported Yosys source lock format"
    );

    let target = env::var("TARGET").expect("TARGET");
    let cache = cache_root();
    let build_key = format!(
        "yosys-static-{}-{}-{}",
        lock.version,
        &lock_digest[..12],
        target
    );
    let prefix = cache.join("builds").join(&build_key);
    let lib_dir = prefix.join("lib");
    let static_lib = lib_dir.join("libcomputwin_yosys.a");

    if !static_lib.exists() {
        let stage = cache
            .join("work")
            .join(format!("{build_key}-{}", std::process::id()));
        if stage.exists() {
            let _ = fs::remove_dir_all(&stage);
        }
        let source = stage.join("yosys-source");
        let build = stage.join("yosys-build");
        fs::create_dir_all(&source).expect("create yosys source dir");

        for entry in &lock.archives {
            let archive = cache
                .join("archives")
                .join(format!("{}.tar.gz", entry.sha256));
            fetch_archive(entry, &archive);
            let dest = if entry.path == "yosys" {
                source.clone()
            } else {
                source.join(&entry.path)
            };
            unpack_strip_one(&archive, &dest);
        }

        // Preserve exact upstream version string (matches tools/verilog/native_yosys.py).
        let version_cmake = source.join("cmake/YosysVersion.cmake");
        let content = fs::read_to_string(&version_cmake).expect("read YosysVersion.cmake");
        let needle = "set(git_distance \"\")";
        assert_eq!(
            content.matches(needle).count(),
            1,
            "unexpected YosysVersion.cmake layout"
        );
        fs::write(
            &version_cmake,
            content.replace(needle, "set(git_distance \"0\")"),
        )
        .expect("update YosysVersion.cmake");

        // Rename driver's `int main(int argc, char **argv)` to `extern "C" int computwin_yosys_main`
        // and include `driver` in `libyosys` so everything links into one static library.
        let driver_cc = source.join("kernel/driver.cc");
        let driver_src = fs::read_to_string(&driver_cc).expect("read kernel/driver.cc");
        let main_sig = "int main(int argc, char **argv)";
        assert_eq!(
            driver_src.matches(main_sig).count(),
            1,
            "unexpected kernel/driver.cc main signature"
        );
        fs::write(
            &driver_cc,
            driver_src.replace(
                main_sig,
                "extern \"C\" int computwin_yosys_main(int argc, char **argv)",
            ),
        )
        .expect("patch kernel/driver.cc for static entry point");

        let cmakelists = source.join("CMakeLists.txt");
        let cmake_src = fs::read_to_string(&cmakelists).expect("read CMakeLists.txt");
        let lib_needle =
            "yosys_expand_components(library_components essentials ${YOSYS_COMPONENTS})";
        assert_eq!(
            cmake_src.matches(lib_needle).count(),
            1,
            "unexpected CMakeLists.txt library_components line"
        );
        fs::write(
            &cmakelists,
            cmake_src.replace(
                lib_needle,
                "yosys_expand_components(library_components essentials driver ${YOSYS_COMPONENTS})",
            ),
        )
        .expect("include driver in libyosys");

        let compiler = env::var("CXX").unwrap_or_else(|_| {
            if target.contains("apple-darwin") {
                "clang++".into()
            } else {
                "g++".into()
            }
        });
        let prefix_flags = format!(
            "-ffile-prefix-map={}=/computwin-build -fdebug-prefix-map={}=/computwin-build",
            stage.display(),
            stage.display()
        );
        let jobs = env::var("COMPUTWIN_BUILD_JOBS")
            .ok()
            .or_else(|| {
                std::thread::available_parallelism()
                    .ok()
                    .map(|n| n.to_string())
            })
            .unwrap_or_else(|| "4".into());

        let mut cmake_args = vec![
            "-S".to_string(),
            source.display().to_string(),
            "-B".to_string(),
            build.display().to_string(),
            "-G".to_string(),
            "Ninja".to_string(),
            "-DCMAKE_BUILD_TYPE=Release".to_string(),
            "-DBUILD_SHARED_LIBS=OFF".to_string(),
            "-DYOSYS_USE_BUNDLED_LIBS=ON".to_string(),
            "-DYOSYS_ENABLE_UNIT_TESTS=OFF".to_string(),
            format!("-DYOSYS_COMPONENTS={}", lock.components.join(";")),
            format!("-DYOSYS_CHECKOUT_INFO={}", &lock.commit[..9]),
            "-DCMAKE_DISABLE_FIND_PACKAGE_Git=TRUE".to_string(),
            format!("-DCMAKE_CXX_COMPILER={compiler}"),
            format!("-DCMAKE_CXX_FLAGS={prefix_flags} -fPIC"),
            format!("-DCMAKE_C_FLAGS={prefix_flags} -fPIC"),
        ];
        for integration in [
            "ABC", "SLANG", "TCL", "READLINE", "EDITLINE", "LIBFFI", "ZLIB",
        ] {
            cmake_args.push(format!("-DYOSYS_WITHOUT_{integration}=ON"));
        }

        let cfg = Command::new("cmake")
            .args(&cmake_args)
            .env("SOURCE_DATE_EPOCH", lock.source_date_epoch.to_string())
            .env("ZERO_AR_DATE", "1")
            .env("LC_ALL", "C")
            .status()
            .expect("run cmake for libyosys");
        assert!(cfg.success(), "cmake configure for libyosys failed");

        let bld = Command::new("cmake")
            .args([
                "--build",
                &build.display().to_string(),
                "--target",
                "libyosys",
                "--parallel",
                &jobs,
            ])
            .env("SOURCE_DATE_EPOCH", lock.source_date_epoch.to_string())
            .env("ZERO_AR_DATE", "1")
            .env("LC_ALL", "C")
            .status()
            .expect("run cmake --build --target libyosys");
        assert!(bld.success(), "cmake build of libyosys failed");

        // Collect libyosys.a and any bundled static archives (fmt, boost_regex, etc.)
        // and combine them into one self-contained libcomputwin_yosys.a.
        let mut archives = Vec::new();
        collect_static_archives(&build, &mut archives);
        archives.sort();
        assert!(
            !archives.is_empty(),
            "no static archives found in {}",
            build.display()
        );

        let tmp_prefix = cache
            .join("builds")
            .join(format!("{build_key}.tmp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_prefix);
        fs::create_dir_all(tmp_prefix.join("lib")).expect("create tmp prefix lib");
        let combined = tmp_prefix.join("lib/libcomputwin_yosys.a");

        if target.contains("apple-darwin") {
            let mut cmd = Command::new("libtool");
            cmd.args(["-static", "-o"]).arg(&combined);
            for a in &archives {
                cmd.arg(a);
            }
            let st = cmd.status().expect("run libtool -static");
            assert!(st.success(), "libtool -static failed");
        } else {
            // GNU ar MRI script combines multiple static archives cleanly on Linux.
            let mut mri = format!("CREATE {}\n", combined.display());
            for a in &archives {
                mri.push_str(&format!("ADDLIB {}\n", a.display()));
            }
            mri.push_str("SAVE\nEND\n");
            let mut child = Command::new("ar")
                .arg("-M")
                .stdin(std::process::Stdio::piped())
                .spawn()
                .expect("spawn ar -M");
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(mri.as_bytes())
                .expect("write MRI script");
            let st = child.wait().expect("wait ar -M");
            assert!(st.success(), "ar -M failed");
        }

        if let Some(parent) = prefix.parent() {
            fs::create_dir_all(parent).expect("create builds dir");
        }
        if !prefix.exists() {
            if fs::rename(&tmp_prefix, &prefix).is_err() {
                let _ = fs::remove_dir_all(&tmp_prefix);
            }
        } else {
            let _ = fs::remove_dir_all(&tmp_prefix);
        }
        let _ = fs::remove_dir_all(&stage);
    }

    assert!(
        static_lib.exists(),
        "missing libcomputwin_yosys.a at {}",
        static_lib.display()
    );
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static:+whole-archive=computwin_yosys");
    if target.contains("apple-darwin") {
        println!("cargo:rustc-link-lib=c++");
    } else if target.contains("linux") {
        println!("cargo:rustc-link-lib=stdc++");
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rustc-link-lib=m");
    }
}
