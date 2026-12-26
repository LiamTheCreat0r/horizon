//! A stand-in for Microsoft's, Xbox Live's, Minecraft's and Mojang's servers, and a small made-up
//! version of the game for them to serve. No file here is Mojang's.

use crate::account::Endpoints;
use crate::files::{Facts, Folders, Pins};
use horizon_platform::prepare::{self, facts};
use serde_json::{json, Value};
use sha1::Digest as _;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

type Pages = HashMap<String, Vec<(u16, Vec<u8>)>>;

#[derive(Default)]
struct Shared {
    /// What each path answers, in turn; the last answer stays.
    pages: Pages,
    /// Every request's path and body.
    asked: Vec<(String, String)>,
}

pub struct Server {
    pub url: String,
    shared: Arc<Mutex<Shared>>,
}

impl Server {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let shared = Arc::new(Mutex::new(Shared::default()));
        let answers = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let answers = answers.clone();
                std::thread::spawn(move || answer(stream, &answers));
            }
        });
        Self { url, shared }
    }

    pub fn page(&self, path: &str, status: u16, body: impl Into<Vec<u8>>) {
        let pages = &mut self.shared.lock().unwrap().pages;
        pages.insert(path.into(), vec![(status, body.into())]);
    }

    pub fn json(&self, path: &str, status: u16, body: Value) {
        self.page(path, status, body.to_string());
    }

    /// `path` first answers this once, then what it answered before.
    pub fn first(&self, path: &str, status: u16, body: Value) {
        let pages = &mut self.shared.lock().unwrap().pages;
        let page = pages.get_mut(path).unwrap();
        page.insert(0, (status, body.to_string().into_bytes()));
    }

    /// What `path` answers now.
    pub fn current(&self, path: &str) -> Vec<u8> {
        self.shared.lock().unwrap().pages[path][0].1.clone()
    }

    /// The bodies `path` was sent, in order.
    pub fn asked(&self, path: &str) -> Vec<String> {
        let asked = &self.shared.lock().unwrap().asked;
        asked
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, body)| body.clone())
            .collect()
    }

    pub fn endpoints(&self) -> Endpoints {
        Endpoints {
            microsoft: self.url.clone(),
            xbox_user: format!("{}/xbox", self.url),
            xsts: format!("{}/xsts", self.url),
            minecraft: self.url.clone(),
        }
    }

    /// Everything a sign-in asks, for a player named Alex who owns the game.
    pub fn owner(&self) {
        self.json(
            "/devicecode",
            200,
            json!({"user_code": "ABCD1234", "device_code": "secret-device", "interval": 1,
                   "expires_in": 900, "verification_uri": "https://www.microsoft.com/link"}),
        );
        self.json(
            "/token",
            200,
            json!({"access_token": "ms", "refresh_token": "new-refresh"}),
        );
        self.json("/xbox", 200, json!({"Token": "xbl"}));
        self.json(
            "/xsts",
            200,
            json!({"Token": "xsts", "DisplayClaims": {"xui": [{"uhs": "hash", "xid": "42"}]}}),
        );
        self.json(
            "/authentication/login_with_xbox",
            200,
            json!({"access_token": "mc", "expires_in": 86400}),
        );
        self.json(
            "/launcher/login",
            200,
            json!({"access_token": "mc-named", "expires_in": 86400}),
        );
        self.json(
            "/entitlements/mcstore",
            200,
            json!({"items": [{"name": "product_minecraft"}]}),
        );
        self.json(
            "/minecraft/profile",
            200,
            json!({"id": "0000-0001", "name": "Alex"}),
        );
    }

    /// Serves a made-up version 9.9 and its facts archive, and returns its pins.
    pub fn game(&self) -> Pins {
        let scratch = tempfile::tempdir().unwrap();
        let jar = client_jar();
        let sha1 = |data: &[u8]| hex(&sha1::Sha1::digest(data));
        let sound = b"a sound".to_vec();
        let index = json!({"objects": {
            "minecraft/sounds/a.ogg": {"hash": sha1(&sound), "size": sound.len()},
            "minecraft/sounds/b.ogg": {"hash": sha1(&sound), "size": sound.len()},
        }})
        .to_string();
        let manifest = json!({
            "id": "9.9",
            "downloads": {"client": {"url": format!("{}/client.jar", self.url),
                "sha1": sha1(&jar), "size": jar.len()}},
            "assetIndex": {"id": "7", "url": format!("{}/index.json", self.url),
                "sha1": sha1(index.as_bytes()), "size": index.len()},
        })
        .to_string();
        let archive = facts_archive(scratch.path(), &hex(&sha2::Sha256::digest(&jar)));
        let pins = Pins {
            version: "9.9".into(),
            manifest_sha1: sha1(manifest.as_bytes()),
            client_sha1: sha1(&jar),
            mojang: self.url.clone(),
            objects: format!("{}/objects", self.url),
            facts: Some(Facts {
                url: format!("{}/facts.zip", self.url),
                sha256: hex(&sha2::Sha256::digest(&archive)),
            }),
        };
        let hash = sha1(&sound);
        self.page(&format!("/objects/{}/{hash}", &hash[..2]), 200, sound);
        self.page(
            &format!("/v1/packages/{}/9.9.json", pins.manifest_sha1),
            200,
            manifest,
        );
        self.page("/client.jar", 200, jar);
        self.page("/index.json", 200, index);
        self.page("/facts.zip", 200, archive);
        pins
    }
}

pub fn folders(dir: &Path) -> Folders {
    Folders {
        data: dir.join("data"),
        shared: dir.join("shared"),
    }
}

fn answer(mut stream: TcpStream, shared: &Mutex<Shared>) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let path = line.split(' ').nth(1)?.to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim().to_ascii_lowercase();
        if header.is_empty() {
            break;
        }
        if let Some(n) = header.strip_prefix("content-length:") {
            length = n.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let (status, page) = {
        let mut shared = shared.lock().unwrap();
        let body = String::from_utf8_lossy(&body).into_owned();
        shared.asked.push((path.clone(), body));
        match shared.pages.get_mut(&path) {
            Some(answers) if answers.len() > 1 => answers.remove(0),
            Some(answers) => answers[0].clone(),
            None => (404, Vec::new()),
        }
    };
    let head = format!(
        "HTTP/1.1 {status} -\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        page.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(&page).ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn client_jar() -> Vec<u8> {
    let mut jar = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let mut members = vec![
        (
            "version.json".to_owned(),
            "{\"world_version\": 1}".to_owned(),
        ),
        ("assets/minecraft/textures/stone.png".into(), "stone".into()),
        ("assets/minecraft/sounds.json".into(), "{}".into()),
        ("data/minecraft/tags/damage_type/a.json".into(), "{}".into()),
        ("data/minecraft/damage_type/fall.json".into(), "{}".into()),
        ("data/minecraft/structure/a.nbt".into(), "nbt".into()),
        ("pack.png".into(), "icon".into()),
    ];
    for folder in WORLDGEN {
        members.push((format!("data/minecraft/{folder}/a.json"), "{}".into()));
    }
    for (name, data) in members {
        jar.start_file(name, options).unwrap();
        jar.write_all(data.as_bytes()).unwrap();
    }
    jar.finish().unwrap().into_inner()
}

/// The facts archive of a preparation made of empty tables, packed by the real packer.
fn facts_archive(dir: &Path, client_sha256: &str) -> Vec<u8> {
    let resources = dir.join("resources");
    let write = |name: &str, data: String| {
        let path = resources.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    };
    write(
        "horizon-resources.json",
        json!({"schema": prepare::SCHEMA, "minecraft": "9.9", "client_sha256": client_sha256,
               "server_sha256": "s", "data_version": 1})
        .to_string(),
    );
    write(
        prepare::STAMP,
        json!({"output_version": prepare::OUTPUT_VERSION}).to_string(),
    );
    for table in TABLES {
        write(table, "{}".into());
    }
    let out = dir.join("facts.zip");
    facts::pack_facts(&resources, &out, &|_| {}).unwrap();
    std::fs::read(out).unwrap()
}

/// The tables docs/prepare-without-java.md's archive must have.
const TABLES: [&str; 23] = [
    "attributes.json",
    "block-behaviours.json",
    "cached-collision.nbt",
    "command-registries.json",
    "commands.json",
    "creative-inventory.json",
    "damage-catalog.json",
    "datafix-tables.json",
    "entity-models.json",
    "entity-types.json",
    "facts.json",
    "gameplay-facts.json",
    "items.json",
    "landing-definitions.json",
    "mob-data.json",
    "model-states.json",
    "movement-properties.nbt",
    "occlusion.nbt",
    "player-float-ids.json",
    "registries.json",
    "render-definitions.json",
    "worldgen/block_flags.json",
    "worldgen/presets.json",
];

/// The data pack's world generator folders a client jar has.
const WORLDGEN: [&str; 19] = [
    "worldgen/noise",
    "worldgen/density_function",
    "worldgen/material_rule",
    "worldgen/material_condition",
    "worldgen/noise_settings",
    "worldgen/carver",
    "worldgen/biome",
    "worldgen/world_preset",
    "worldgen/feature",
    "worldgen/placed_feature",
    "worldgen/block_state_provider",
    "tags/worldgen/biome",
    "tags/worldgen/feature",
    "tags/block",
    "tags/fluid",
    "worldgen/processor_list",
    "worldgen/template_pool",
    "worldgen/structure",
    "worldgen/structure_set",
];
