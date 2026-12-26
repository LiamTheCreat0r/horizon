//! The game's files, on the phone and without Java (docs/prepare-without-java.md): the client jar
//! and the assets come straight from Mojang, each checked against the SHA-1 Mojang lists, and the
//! version's computed tables come from a facts archive made once on a computer. `horizon-prepare`
//! puts the two together.
//!
//! Neither system lets an app download new program code, so a build of the app plays the one
//! version it was made for: the one research-lock.json pins.

use crate::http;
use crate::i18n::{tr, trf};
use horizon_platform::prepare::facts;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

/// Files downloaded at a time: a version is thousands of small assets.
const JOBS: usize = 12;

/// The version this build plays, and where its files are.
#[derive(Clone)]
pub struct Pins {
    pub version: String,
    pub manifest_sha1: String,
    pub client_sha1: String,
    pub mojang: String,
    pub objects: String,
    pub facts: Option<Facts>,
}

/// The published facts archive this build downloads.
#[derive(Clone)]
pub struct Facts {
    pub url: String,
    pub sha256: String,
}

impl Pins {
    /// research-lock.json's version, and the facts archive named at build time
    /// (`HORIZON_FACTS_URL` with `HORIZON_FACTS_SHA256`), if any.
    pub fn built_in() -> Self {
        let lock: Value = serde_json::from_str(include_str!("../../research-lock.json"))
            .expect("research-lock.json is part of the build");
        let field = |name: &str| {
            lock["minecraft"][name]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        let facts = match (
            option_env!("HORIZON_FACTS_URL"),
            option_env!("HORIZON_FACTS_SHA256"),
        ) {
            (Some(url), Some(sha256)) if url.starts_with("https://") => Some(Facts {
                url: url.into(),
                sha256: sha256.into(),
            }),
            _ => None,
        };
        Self {
            version: field("version"),
            manifest_sha1: field("manifest_sha1"),
            client_sha1: field("client_sha1"),
            mojang: "https://piston-meta.mojang.com".into(),
            objects: "https://resources.download.minecraft.net".into(),
            facts,
        }
    }

    /// The facts archive's name (docs/prepare-without-java.md).
    pub fn facts_name(&self) -> String {
        format!("horizon-facts-{}.zip", self.version)
    }
}

/// The launcher's folders.
#[derive(Clone)]
pub struct Folders {
    /// Private to the app: the account, the game's files, logs.
    pub data: PathBuf,
    /// Where the player can reach files too: worlds, screenshots, and a facts archive they copied
    /// in themselves.
    pub shared: PathBuf,
}

impl Folders {
    pub fn resources(&self, version: &str) -> PathBuf {
        self.data.join("versions").join(version)
    }
    pub fn game(&self) -> PathBuf {
        self.shared.join("game")
    }
    pub fn home(&self) -> PathBuf {
        self.data.join("home")
    }
    pub fn sessions(&self) -> PathBuf {
        self.data.join("sessions")
    }
    fn downloads(&self) -> PathBuf {
        self.data.join("minecraft")
    }
}

/// What an install is doing, for the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub step: Step,
    /// 0 to 1 within the step; None while it can't be told.
    pub fraction: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Step {
    #[default]
    Checking,
    Game,
    Sounds,
    Preparing,
}

/// Why an install stopped.
#[derive(Debug, PartialEq)]
pub enum Stopped {
    Cancelled,
    Failed(String),
}

impl From<String> for Stopped {
    fn from(e: String) -> Self {
        Self::Failed(e)
    }
}

/// Whether the version's files are complete and made by this build's preparer.
pub fn ready(folders: &Folders, pins: &Pins) -> bool {
    use horizon_platform::prepare;
    let read = |name: &str| -> Option<Value> {
        let file = folders.resources(&pins.version).join(name);
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    };
    let (Some(manifest), Some(stamp)) = (read("horizon-resources.json"), read(prepare::STAMP))
    else {
        return false;
    };
    manifest["minecraft"].as_str() == Some(&pins.version)
        && manifest["schema"].as_i64() == Some(prepare::SCHEMA)
        && stamp["output_version"].as_u64() == Some(prepare::OUTPUT_VERSION.into())
}

struct File {
    url: String,
    sha1: String,
    size: u64,
    path: PathBuf,
}

/// Whether this build can prepare the game at all: a facts archive it can download, or one the
/// player copied in.
pub fn has_facts(folders: &Folders, pins: &Pins) -> bool {
    pins.facts.is_some() || folders.shared.join(pins.facts_name()).is_file()
}

/// Downloads and prepares the version. Files already there and whole are kept, so an install that
/// stopped half way goes on where it was; the old files stay in place until the new ones are
/// complete.
pub fn install(
    folders: &Folders,
    pins: &Pins,
    cancel: &AtomicBool,
    progress: &(dyn Fn(Progress) + Sync),
) -> Result<(), Stopped> {
    let at = |step, fraction| progress(Progress { step, fraction });
    at(Step::Checking, None);
    let version = &pins.version;
    let store = folders.downloads();
    let facts = facts_archive(folders, pins, &store, cancel)?;

    let manifest = File {
        url: format!(
            "{}/v1/packages/{}/{version}.json",
            pins.mojang, pins.manifest_sha1
        ),
        sha1: pins.manifest_sha1.clone(),
        size: 0,
        path: store.join("versions").join(format!("{version}.json")),
    };
    fetch(&manifest, cancel, &|_| {})?;
    let manifest = read_json(&manifest.path)?;
    let client = listed(
        &manifest["downloads"]["client"],
        store.join("versions").join(format!("{version}.jar")),
    )?;
    if client.sha1 != pins.client_sha1 {
        return Err(unexpected().into());
    }
    let index = &manifest["assetIndex"];
    let id = index["id"].as_str().ok_or_else(unexpected)?;
    if !matches!(
        Path::new(id).components().collect::<Vec<_>>()[..],
        [Component::Normal(_)]
    ) {
        return Err(unexpected().into());
    }
    let assets = store.join("assets");
    let index = listed(index, assets.join("indexes").join(format!("{id}.json")))?;

    fetch_all(&[client, index], cancel, &|f| at(Step::Game, Some(f)))?;
    let index = assets.join("indexes").join(format!("{id}.json"));
    let objects = objects(&read_json(&index)?, &pins.objects, &assets)?;
    fetch_all(&objects, cancel, &|f| at(Step::Sounds, Some(f)))?;

    at(Step::Preparing, None);
    let versions = folders.data.join("versions");
    let staging = versions.join(".new");
    remove(&staging)?;
    make(&versions)?;
    facts::assemble(
        &facts::Sources {
            facts: &facts,
            client_jar: &store.join("versions").join(format!("{version}.jar")),
            asset_index: &index,
            assets_dir: Some(&assets),
        },
        &staging,
        &|_| {},
        &|f| at(Step::Preparing, Some(f)),
    )?;
    sounds(&read_json(&index)?, &assets, &staging)?;
    if cancel.load(Relaxed) {
        return Err(Stopped::Cancelled);
    }
    let current = folders.resources(version);
    let old = versions.join(".old");
    remove(&old)?;
    if current.exists() {
        std::fs::rename(&current, &old).map_err(storage)?;
    }
    std::fs::rename(&staging, &current).map_err(storage)?;
    // The prepared files hold everything the game reads; the downloads would only double the space.
    // Nothing is lost if this fails: the version is ready.
    let _ = remove(&old);
    let _ = remove(&store);
    Ok(())
}

/// The facts archive: the one the player copied in, else the published one, checked against the
/// SHA-256 this build names.
fn facts_archive(
    folders: &Folders,
    pins: &Pins,
    store: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, Stopped> {
    let copied = folders.shared.join(pins.facts_name());
    if copied.is_file() {
        return Ok(copied);
    }
    let Some(facts) = &pins.facts else {
        return Err(no_facts(pins).into());
    };
    let path = store.join(pins.facts_name());
    download::<sha2::Sha256>(&facts.url, &facts.sha256, &path, "Horizon", cancel, &|_| {})?;
    Ok(path)
}

pub fn no_facts(pins: &Pins) -> String {
    trf(
        "This build has no prepared tables for Minecraft {version} ({file}), so it can't get the game ready.",
        &[("version", &pins.version), ("file", &pins.facts_name())],
    )
}

fn unexpected() -> String {
    tr("Mojang's version file is not the one this build expects.")
}

fn storage(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::StorageFull {
        return tr("There is not enough free space on this device.");
    }
    trf(
        "Could not write the game's files: {error}",
        &[("error", &e.to_string())],
    )
}

fn make(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(storage)
}

fn remove(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(storage(e)),
        _ => Ok(()),
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(storage)?;
    serde_json::from_slice(&bytes).map_err(|_| unexpected())
}

/// A file as Mojang lists it: `url`, `sha1`, `size`.
fn listed(entry: &Value, path: PathBuf) -> Result<File, String> {
    let field = |name: &str| entry[name].as_str().ok_or_else(unexpected);
    Ok(File {
        url: field("url")?.to_owned(),
        sha1: field("sha1")?.to_owned(),
        size: entry["size"].as_u64().unwrap_or(0),
        path,
    })
}

/// The asset index's objects, each once (several names can share one).
fn objects(index: &Value, base: &str, assets: &Path) -> Result<Vec<File>, String> {
    let mut found = HashMap::new();
    for object in index["objects"]
        .as_object()
        .ok_or_else(unexpected)?
        .values()
    {
        let hash = object["hash"].as_str().ok_or_else(unexpected)?;
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(unexpected());
        }
        found.insert(hash, object["size"].as_u64().unwrap_or(0));
    }
    Ok(found
        .into_iter()
        .map(|(hash, size)| File {
            url: format!("{base}/{}/{hash}", &hash[..2]),
            sha1: hash.to_owned(),
            size,
            path: assets.join("objects").join(&hash[..2]).join(hash),
        })
        .collect())
}

/// Puts the index's sounds where the game reads them. `assemble` leaves them out: on a computer
/// they are a step of their own (`horizon-prepare sounds`), which needs a checkout.
fn sounds(index: &Value, assets: &Path, resources: &Path) -> Result<(), String> {
    let all = index["objects"].as_object().ok_or_else(unexpected)?;
    for (name, object) in all {
        if name != "minecraft/sounds.json" && !name.starts_with("minecraft/sounds/") {
            continue;
        }
        let inside = Path::new(name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let hash = object["hash"].as_str().filter(|_| inside);
        let hash = hash.ok_or_else(unexpected)?;
        let from = assets.join("objects").join(&hash[..2]).join(hash);
        let to = resources.join("assets").join(name);
        if let Some(dir) = to.parent() {
            make(dir)?;
        }
        // The jar has a sounds.json of its own.
        match std::fs::remove_file(&to) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(storage(e)),
            _ => {}
        }
        // A link needs no second copy of 380 MB; Android may refuse one.
        if std::fs::hard_link(&from, &to).is_err() {
            std::fs::copy(&from, &to).map_err(storage)?;
        }
    }
    Ok(())
}

/// Fetches `files`, [`JOBS`] at a time, and reports the share of their bytes that is done. The
/// first failure stops the rest.
fn fetch_all(
    files: &[File],
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<(), Stopped> {
    let total = files.iter().map(|f| f.size).sum::<u64>().max(1);
    let done = AtomicU64::new(0);
    let next = AtomicUsize::new(0);
    let failed: Mutex<Option<Stopped>> = Mutex::new(None);
    let failure = || failed.lock().unwrap_or_else(|e| e.into_inner());
    std::thread::scope(|scope| {
        for _ in 0..JOBS.min(files.len()) {
            scope.spawn(|| {
                while let Some(file) = files.get(next.fetch_add(1, Relaxed)) {
                    if failure().is_some() {
                        return;
                    }
                    let got = fetch(file, cancel, &|bytes| {
                        let done = done.fetch_add(bytes, Relaxed) + bytes;
                        progress((done as f64 / total as f64).min(1.0) as f32);
                    });
                    if let Err(e) = got {
                        failure().get_or_insert(e);
                        return;
                    }
                }
            });
        }
    });
    let failed = failure().take();
    failed.map_or(Ok(()), Err)
}

/// Fetches one file from Mojang, with two more tries for a connection that drops.
fn fetch(file: &File, cancel: &AtomicBool, arrived: &dyn Fn(u64)) -> Result<(), Stopped> {
    let mut tries = 0;
    loop {
        match download::<sha1::Sha1>(&file.url, &file.sha1, &file.path, "Mojang", cancel, arrived) {
            Err(Stopped::Failed(_)) if tries < 2 => tries += 1,
            result => return result,
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Copies `from` through a hash to `to`; `arrived` gets each piece's size, and `unread` says what
/// it means that `from` broke off.
fn hashed<D: sha1::Digest>(
    mut from: impl Read,
    mut to: impl std::io::Write,
    cancel: &AtomicBool,
    arrived: &dyn Fn(u64),
    unread: &dyn Fn() -> String,
) -> Result<String, Stopped> {
    let mut hash = D::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        if cancel.load(Relaxed) {
            return Err(Stopped::Cancelled);
        }
        match from.read(&mut buffer) {
            Ok(0) => return Ok(hex(&hash.finalize())),
            Ok(n) => {
                hash.update(&buffer[..n]);
                to.write_all(&buffer[..n]).map_err(storage)?;
                arrived(n as u64);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Stopped::Failed(unread())),
        }
    }
}

/// Downloads `url` to `path` unless the file is there and whole. It takes its name only once its
/// hash is right.
fn download<D: sha1::Digest>(
    url: &str,
    expected: &str,
    path: &Path,
    service: &str,
    cancel: &AtomicBool,
    arrived: &dyn Fn(u64),
) -> Result<(), Stopped> {
    if let Ok(file) = std::fs::File::open(path) {
        match hashed::<D>(file, std::io::sink(), cancel, &|_| {}, &String::new) {
            Ok(found) if found.eq_ignore_ascii_case(expected) => {
                arrived(std::fs::metadata(path).map_or(0, |m| m.len()));
                return Ok(());
            }
            Err(Stopped::Cancelled) => return Err(Stopped::Cancelled),
            _ => {}
        }
    }
    if let Some(dir) = path.parent() {
        make(dir)?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(".part");
    let partial = PathBuf::from(partial);
    let body = http::open(url, service)?;
    let mut file = std::fs::File::create(&partial).map_err(storage)?;
    let found = hashed::<D>(body, &mut file, cancel, arrived, &|| {
        http::unreachable(service)
    })?;
    if !found.eq_ignore_ascii_case(expected) {
        let _ = std::fs::remove_file(&partial);
        return Err(Stopped::Failed(trf(
            "A file from {service} arrived damaged. Try again.",
            &[("service", service)],
        )));
    }
    file.flush().map_err(storage)?;
    std::fs::rename(&partial, path).map_err(storage)?;
    Ok(())
}
