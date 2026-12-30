//! Preparing the game on an iPhone, which can't run Java or any other program
//! (docs/prepare-without-java.md): the player's Minecraft files come from Mojang, and the
//! version's computed tables from the facts archive that came with the app.
use horizon_platform::prepare::facts;
use serde_json::Value;
use std::path::{Component, Path};
use std::{fs, io};

pub struct Sources<'a> {
    pub facts: &'a Path,
    /// Minecraft's folder, in the official launcher's layout.
    pub minecraft: &'a Path,
    pub version: &'a str,
}

/// Puts the version's files together at `out`. The files there stay as they are until the new ones
/// are complete.
pub fn assemble(
    sources: &Sources,
    out: &Path,
    log: &dyn Fn(String),
    stopped: &dyn Fn() -> bool,
) -> Result<(), String> {
    let version = sources.version;
    let files = sources.minecraft.join("versions").join(version);
    let assets = sources.minecraft.join("assets");
    let manifest = read_json(&files.join(format!("{version}.json")))?;
    let id = manifest["assetIndex"]["id"]
        .as_str()
        .ok_or("The version file names no asset index")?;
    let index = assets
        .join("indexes")
        .join(crate::mojang::relative(&format!("{id}.json"))?);
    let beside = |suffix: &str| {
        let mut name = out.file_name().unwrap_or_default().to_owned();
        name.push(suffix);
        out.with_file_name(name)
    };
    let (new, old) = (beside(".new"), beside(".old"));
    remove(&new)?;
    facts::assemble(
        &facts::Sources {
            facts: sources.facts,
            client_jar: &files.join(format!("{version}.jar")),
            asset_index: &index,
            assets_dir: Some(&assets),
        },
        &new,
        &|line| log(line.into()),
        &|_| {},
    )?;
    let silent = sounds(&read_json(&index)?, &assets, &new)?;
    if silent > 0 {
        log(format!("{silent} sounds are missing: they stay silent"));
    }
    if stopped() {
        remove(&new)?;
        return Err(crate::backend::prepare_job::cancelled());
    }
    remove(&old)?;
    match fs::rename(out, &old) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(said(out, e)),
        _ => {}
    }
    fs::rename(&new, out).map_err(|e| {
        let _ = fs::rename(&old, out);
        said(out, e)
    })?;
    // The new files are complete: what is left over only takes space.
    let _ = remove(&old);
    Ok(())
}

fn said(path: &Path, e: io::Error) -> String {
    format!("{}: {e}", path.display())
}

fn remove(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(said(dir, e)),
        _ => Ok(()),
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| said(path, e))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Puts the asset index's sounds where the game reads them, which assembling leaves out. Returns
/// how many weren't downloaded.
fn sounds(index: &Value, assets: &Path, resources: &Path) -> Result<usize, String> {
    let all = index["objects"]
        .as_object()
        .ok_or("The asset index has no objects")?;
    let mut missing = 0;
    for (name, object) in all {
        if name != "minecraft/sounds.json" && !name.starts_with("minecraft/sounds/") {
            continue;
        }
        let inside = Path::new(name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let hash = object["hash"]
            .as_str()
            .filter(|hash| {
                inside && hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .ok_or_else(|| format!("The asset index has a wrong entry: {name}"))?;
        let from = assets.join("objects").join(&hash[..2]).join(hash);
        if !from.is_file() {
            missing += 1;
            continue;
        }
        let to = resources.join("assets").join(name);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(|e| said(dir, e))?;
        }
        // The jar has a sounds.json of its own.
        match fs::remove_file(&to) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(said(&to, e)),
            _ => {}
        }
        // A link needs no second copy of 380 MB.
        if fs::hard_link(&from, &to).is_err() {
            fs::copy(&from, &to).map_err(|e| said(&to, e))?;
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_go_where_the_game_reads_them() {
        let root = std::env::temp_dir().join(format!("horizon-sounds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (assets, out) = (root.join("assets"), root.join("out"));
        let object = |hash: &str, data: &str| {
            let dir = assets.join("objects").join(&hash[..2]);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(hash), data).unwrap();
        };
        let hash = |c: char| String::from_iter([c; 40]);
        object(&hash('a'), "list");
        object(&hash('b'), "dig");
        object(&hash('c'), "words");
        fs::create_dir_all(out.join("assets/minecraft")).unwrap();
        fs::write(out.join("assets/minecraft/sounds.json"), "the jar's").unwrap();
        let index = serde_json::json!({"objects": {
            "minecraft/sounds.json": {"hash": hash('a')},
            "minecraft/sounds/dig/stone1.ogg": {"hash": hash('b')},
            "minecraft/lang/fr_fr.json": {"hash": hash('c')},
            "minecraft/sounds/dig/stone2.ogg": {"hash": hash('d')},
        }});
        assert_eq!(sounds(&index, &assets, &out), Ok(1));
        let read = |name: &str| fs::read_to_string(out.join("assets/minecraft").join(name)).ok();
        assert_eq!(read("sounds.json").as_deref(), Some("list"));
        assert_eq!(read("sounds/dig/stone1.ogg").as_deref(), Some("dig"));
        assert_eq!(read("sounds/dig/stone2.ogg"), None);
        assert_eq!(read("lang/fr_fr.json"), None);

        let outside = serde_json::json!({"objects": {
            "minecraft/sounds/../../../../x": {"hash": hash('b')},
        }});
        assert!(sounds(&outside, &assets, &out).is_err());
        assert!(!root.join("x").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
