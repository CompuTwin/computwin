use std::{fs, path::PathBuf};

pub(crate) fn project() -> tempfile::TempDir {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    for name in [
        "examples/designs/binary-cable-shuffle/design.v",
        "examples/designs/binary-cable-shuffle/design.json",
        "examples/designs/binary-cable-shuffle/generation.lock.json",
        "examples/designs/binary-cable-shuffle/mapping.json",
        "examples/designs/binary-cable-shuffle/mapping.py",
        "scripts/generate_binary_shuffle_part.py",
        "specifications/configured/binary-shuffle-part.json",
        "specifications/configured/binary-shuffle-support.json",
        "libraries/devices/binary_shuffle_part.v",
        "libraries/devices/binary_shuffle_support.v",
    ] {
        let target = directory.path().join(name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(root.join(name), target).unwrap();
    }
    directory
}
