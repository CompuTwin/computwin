use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct TclSourceLock {
    format: String,
    version: String,
    commit: String,
    url: String,
    sha256: String,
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

fn fetch_archive(lock: &TclSourceLock, archive: &Path) {
    if archive.exists() {
        let actual = sha256_file(archive);
        assert_eq!(
            actual,
            lock.sha256,
            "cached Tcl archive checksum mismatch at {}",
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
        .arg(&lock.url)
        .status()
        .expect("spawn curl to download pinned Tcl source");
    assert!(status.success(), "failed to download {}", lock.url);
    let actual = sha256_file(&tmp);
    if actual != lock.sha256 {
        let _ = fs::remove_file(&tmp);
        panic!(
            "Tcl source archive checksum mismatch: expected {}, got {actual}",
            lock.sha256
        );
    }
    fs::rename(&tmp, archive).expect("move verified Tcl archive into cache");
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let lock_path = manifest_dir.join("../../tools/verilog/tcl-source.json");
    println!("cargo:rerun-if-changed={}", lock_path.display());
    println!("cargo:rerun-if-changed=src/shim.c");
    println!("cargo:rerun-if-env-changed=COMPUTWIN_NATIVE_CACHE_DIR");

    let lock: TclSourceLock =
        serde_json::from_slice(&fs::read(&lock_path).expect("read tools/verilog/tcl-source.json"))
            .expect("parse tcl-source.json");
    assert_eq!(
        lock.format, "computwin.tcl-source.v1",
        "unsupported Tcl source lock format"
    );

    let target = env::var("TARGET").expect("TARGET");
    let build_script_hash = sha256_file(&manifest_dir.join("build.rs"));
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("build.rs").display()
    );
    let cache = cache_root();
    let archive = cache
        .join("archives")
        .join(format!("{}.tar.gz", lock.sha256));
    let build_key = format!(
        "tcl-nocf-{}-{}-{}-{}",
        lock.version,
        &lock.sha256[..12],
        &build_script_hash[..12],
        target
    );
    let prefix = cache.join("builds").join(&build_key);
    let lib_dir = prefix.join("lib");
    let include_dir = prefix.join("include");
    let static_lib = lib_dir.join("libtcl9.0.a");

    if !static_lib.exists() || !include_dir.join("tcl.h").exists() {
        fetch_archive(&lock, &archive);
        let stage = cache
            .join("work")
            .join(format!("{build_key}-{}", std::process::id()));
        if stage.exists() {
            let _ = fs::remove_dir_all(&stage);
        }
        fs::create_dir_all(&stage).expect("create Tcl build workdir");

        // Extract tarball
        let gz = fs::File::open(&archive).expect("open verified Tcl archive");
        let dec = flate2::read::GzDecoder::new(gz);
        let mut tar = tar::Archive::new(dec);
        tar.unpack(&stage).expect("extract Tcl source archive");

        let src_dir = stage.join(format!("tcl-{}", lock.commit));
        // Calls from Tcl enter the accounting shim. Keep the allocator's own
        // malloc/copy/free path for a moving realloc entirely below the shim,
        // so a block gets exactly one accounting header.
        let thread_alloc = src_dir.join("generic/tclThreadAlloc.c");
        let alloc_src = fs::read_to_string(&thread_alloc).expect("read tclThreadAlloc.c");
        let patched_alloc = alloc_src
            .replace("TclpAlloc(", "computwin_tclp_alloc_orig(")
            .replace("TclpRealloc(", "computwin_tclp_realloc_orig(")
            .replace("TclpFree(", "computwin_tclp_free_orig(");
        assert!(
            patched_alloc.contains("computwin_tclp_alloc_orig(")
                && patched_alloc.contains("computwin_tclp_realloc_orig(")
                && patched_alloc.contains("computwin_tclp_free_orig("),
            "failed to wrap TclpAlloc/TclpRealloc/TclpFree in tclThreadAlloc.c"
        );

        // Tcl_Obj instances are recycled from per-thread slabs allocated via TclpSysAlloc,
        // bypassing TclpAlloc. Count checked-out objects as logical live memory instead.
        let alloc_src = patched_alloc.replacen(
            "#include \"tclInt.h\"",
            "#include \"tclInt.h\"\n\
             extern void computwin_tcl_obj_alloc(void *, size_t);\n\
             extern void computwin_tcl_obj_free(void *, size_t);",
            1,
        );
        let alloc_src = alloc_src.replacen(
            "    return objPtr;",
            "    computwin_tcl_obj_alloc(objPtr, sizeof(Tcl_Obj));\n    return objPtr;",
            1,
        );
        let alloc_src = alloc_src.replacen(
            "TclThreadFreeObj(\n    Tcl_Obj *objPtr)\n{\n    Cache *cachePtr;",
            "TclThreadFreeObj(\n    Tcl_Obj *objPtr)\n{\n    computwin_tcl_obj_free(objPtr, sizeof(Tcl_Obj));\n    Cache *cachePtr;",
            1,
        );
        assert!(
            alloc_src.contains("computwin_tcl_obj_alloc(objPtr")
                && alloc_src.contains("computwin_tcl_obj_free(objPtr"),
            "failed to instrument Tcl_Obj allocation/free"
        );
        fs::write(&thread_alloc, alloc_src).expect("write instrumented Tcl object allocator");

        // Tcl's Attempt allocator APIs are recoverable, unlike Tcl_Alloc which panics on NULL.
        // Preflight their requested live size so one enormous [string repeat] cannot exceed the
        // authored budget before the async cancellation is delivered.
        let ckalloc_path = src_dir.join("generic/tclCkalloc.c");
        let ckalloc_src = fs::read_to_string(&ckalloc_path).expect("read Tcl checked allocator");
        let ckalloc_src = ckalloc_src.replacen(
            "#include \"tclInt.h\"",
            "#include \"tclInt.h\"\n\
             extern int computwin_tcl_attempt_alloc_exceeded(size_t);\n\
             extern int computwin_tcl_attempt_realloc_exceeded(void *, size_t);",
            1,
        );
        let ckalloc_src = ckalloc_src.replacen(
            "    return (char *)TclpAlloc(size);",
            "    if (computwin_tcl_attempt_alloc_exceeded(size)) return NULL;\n\
             return (char *)TclpAlloc(size);",
            1,
        );
        let ckalloc_src = ckalloc_src.replacen(
            "    return (char *)TclpRealloc(ptr, size);",
            "    if (computwin_tcl_attempt_realloc_exceeded(ptr, size)) return NULL;\n\
             return (char *)TclpRealloc(ptr, size);",
            1,
        );
        assert!(
            ckalloc_src.contains("computwin_tcl_attempt_alloc_exceeded(size)")
                && ckalloc_src.contains("computwin_tcl_attempt_realloc_exceeded(ptr, size)"),
            "failed to add recoverable Tcl allocation preflight"
        );
        fs::write(ckalloc_path, ckalloc_src).expect("write budget-aware Tcl checked allocator");

        // TclStringRepeat has a pure-bytearray fast path using Tcl_SetByteArrayLength,
        // whose Tcl_Alloc failure panics. It has the interpreter context and a checked size,
        // so preflight this allocation before entering that panic-prone API.
        let string_obj_path = src_dir.join("generic/tclStringObj.c");
        let string_obj_src =
            fs::read_to_string(&string_obj_path).expect("read Tcl string object implementation");
        let string_obj_src = string_obj_src.replacen(
            "#include \"tclStringRep.h\"",
            "#include \"tclStringRep.h\"\n\
             extern int computwin_tcl_preflight_allocation(size_t);",
            1,
        );
        let string_obj_src = string_obj_src.replacen(
            "    if (binary) {\n\t/* Efficiently produce a pure byte array result */",
            "    size_t requestedBytes;\n\
             \tif ((size_t)count > (size_t)-1 / (size_t)length / (unichar ? sizeof(Tcl_UniChar) : 1)) {\n\
             \t    if (interp) Tcl_SetObjResult(interp, Tcl_NewStringObj(\"Tcl string size overflow\", -1));\n\
             \t    return NULL;\n\
             \t}\n\
             \trequestedBytes = (size_t)count * (size_t)length * (unichar ? sizeof(Tcl_UniChar) : 1);\n\
             \tif (computwin_tcl_preflight_allocation(requestedBytes)) {\n\
             \t    if (interp) Tcl_SetObjResult(interp, Tcl_NewStringObj(\"constraint evaluation memory budget exceeded\", -1));\n\
             \t    return NULL;\n\
             \t}\n\
             \n\
             \tif (binary) {\n\t/* Efficiently produce a pure byte array result */",
            1,
        );
        assert!(
            string_obj_src.contains("computwin_tcl_preflight_allocation(requestedBytes)"),
            "failed to preflight TclStringRepeat result allocation"
        );
        fs::write(string_obj_path, string_obj_src).expect("write guarded Tcl string repeat");

        // The fallback allocator used without threads has its own Tclp allocator definitions.
        let alloc_path = src_dir.join("generic/tclAlloc.c");
        if alloc_path.exists() {
            let alloc_src = fs::read_to_string(&alloc_path).expect("read Tcl fallback allocator");
            let patched = alloc_src
                .replacen("\nTclpAlloc(\n", "\ncomputwin_tclp_alloc_orig(\n", 1)
                .replacen("\nTclpRealloc(\n", "\ncomputwin_tclp_realloc_orig(\n", 1)
                .replacen("\nTclpFree(\n", "\ncomputwin_tclp_free_orig(\n", 1);
            fs::write(alloc_path, patched).expect("write wrapped Tcl fallback allocator");
        }
        let unix_dir = src_dir.join("unix");
        assert!(
            unix_dir.is_dir(),
            "expected Tcl unix/ dir at {}",
            unix_dir.display()
        );
        let obj_dir = stage.join("build");
        fs::create_dir_all(&obj_dir).expect("create Tcl objdir");

        // We build just the static library. Tcl records its configured install
        // directories and __FILE__ in the library, so use a stable, unused prefix
        // and keep the build machine's cache path out of the shipped executable.
        let cflags = format!(
            "-O2 -fPIC -ffile-prefix-map={}=/computwin-build",
            stage.display()
        );
        let configure_status = Command::new(unix_dir.join("configure"))
            .current_dir(&obj_dir)
            .args([
                "--prefix=/computwin-build/tcl",
                "--disable-shared",
                "--enable-threads",
                "--disable-load",
                "--disable-symbols",
                "--disable-zipfs",
                "--disable-corefoundation",
                "--without-tzdata",
            ])
            .env("CFLAGS", cflags)
            .status()
            .expect("run Tcl configure");
        assert!(configure_status.success(), "Tcl configure failed");

        let jobs = env::var("COMPUTWIN_BUILD_JOBS")
            .ok()
            .or_else(|| {
                std::thread::available_parallelism()
                    .ok()
                    .map(|n| n.to_string())
            })
            .unwrap_or_else(|| "4".into());

        let make_status = Command::new("make")
            .current_dir(&obj_dir)
            .args([&format!("-j{jobs}"), "libtcl9.0.a"])
            .status()
            .expect("run make libtcl9.0.a");
        assert!(make_status.success(), "make libtcl9.0.a failed");

        // Copy static archive and headers into atomic cache prefix
        let tmp_prefix = cache
            .join("builds")
            .join(format!("{build_key}.tmp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_prefix);
        fs::create_dir_all(tmp_prefix.join("lib")).expect("create prefix lib");
        fs::create_dir_all(tmp_prefix.join("include")).expect("create prefix include");
        fs::copy(
            obj_dir.join("libtcl9.0.a"),
            tmp_prefix.join("lib/libtcl9.0.a"),
        )
        .expect("copy libtcl9.0.a");
        for header in [
            "tcl.h",
            "tclDecls.h",
            "tclPlatDecls.h",
            "tclTomMath.h",
            "tclTomMathDecls.h",
        ] {
            let src_h = src_dir.join("generic").join(header);
            if src_h.exists() {
                fs::copy(&src_h, tmp_prefix.join("include").join(header)).expect("copy Tcl header");
            }
        }
        // Also copy libtommath/tommath.h if needed
        let tommath = src_dir.join("libtommath/tommath.h");
        if tommath.exists() {
            fs::copy(&tommath, tmp_prefix.join("include/tommath.h")).ok();
        }

        if let Some(parent) = prefix.parent() {
            fs::create_dir_all(parent).expect("create builds cache dir");
        }
        if !prefix.exists() {
            if fs::rename(&tmp_prefix, &prefix).is_err() {
                // Another parallel build beat us to it; verify prefix exists.
                let _ = fs::remove_dir_all(&tmp_prefix);
            }
        } else {
            let _ = fs::remove_dir_all(&tmp_prefix);
        }
        let _ = fs::remove_dir_all(&stage);
    }

    assert!(
        static_lib.exists(),
        "missing built libtcl9.0.a at {}",
        static_lib.display()
    );

    cc::Build::new()
        .file("src/shim.c")
        .include(&include_dir)
        .flag_if_supported("-O2")
        .compile("computwin_tcl_shim");

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=tcl9.0");
    println!("cargo:rustc-link-lib=z");
    println!("cargo:rustc-link-lib=m");
    if target.contains("linux") {
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=dl");
    }
}
