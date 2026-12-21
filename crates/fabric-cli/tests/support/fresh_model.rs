use fabric_engine::model_store::{self, Seal, StoredModel};
use std::{fs, path::Path};

/// Open the sole model representation written by a fresh build or workspace save.
pub fn load(dir: &Path) -> (Seal, StoredModel) {
    for legacy in ["system-model.json", "trust/system-model.json", "meta.json"] {
        assert!(
            !dir.join(legacy).exists(),
            "fresh model contains {legacy} in {}",
            dir.display()
        );
    }
    let seal = Seal::from_json(&fs::read(dir.join(model_store::SEAL_FILE)).unwrap()).unwrap();
    assert!(
        seal.graph.is_none(),
        "fresh model declares a separate graph"
    );
    let stored = model_store::read_sealed(&dir.join(model_store::MODEL_FILE), &seal).unwrap();
    (seal, stored)
}
