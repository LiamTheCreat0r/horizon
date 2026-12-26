//! Where the signed-in account is kept: the Keychain on iOS, and on Android a file in the app's
//! private storage, which no other app can read and no backup copies
//! (`android:allowBackup="false"`).

use std::path::Path;

#[cfg(not(target_os = "ios"))]
mod system {
    use std::io::Write as _;
    use std::path::{Path, PathBuf};

    fn file(data: &Path) -> PathBuf {
        data.join("account.json")
    }

    pub fn load(data: &Path) -> Option<String> {
        std::fs::read_to_string(file(data)).ok()
    }

    pub fn save(data: &Path, secret: &str) -> Result<(), String> {
        std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
        let partial = data.join("account.json.tmp");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&partial)
            .and_then(|mut f| f.write_all(secret.as_bytes()).and_then(|()| f.sync_all()))
            .and_then(|()| std::fs::rename(&partial, file(data)))
            .map_err(|e| e.to_string())
    }

    pub fn delete(data: &Path) -> Result<(), String> {
        match std::fs::remove_file(file(data)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

#[cfg(target_os = "ios")]
mod system {
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    use std::path::Path;

    const SERVICE: &str = "dev.horizon.mobile";
    const ACCOUNT: &str = "minecraft";
    /// errSecItemNotFound.
    const NOT_FOUND: i32 = -25300;

    pub fn load(_: &Path) -> Option<String> {
        String::from_utf8(get_generic_password(SERVICE, ACCOUNT).ok()?).ok()
    }

    pub fn save(_: &Path, secret: &str) -> Result<(), String> {
        set_generic_password(SERVICE, ACCOUNT, secret.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn delete(_: &Path) -> Result<(), String> {
        match delete_generic_password(SERVICE, ACCOUNT) {
            Err(e) if e.code() != NOT_FOUND => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

pub fn load(data: &Path) -> Option<crate::account::SignedIn> {
    serde_json::from_str(&system::load(data)?).ok()
}

pub fn save(data: &Path, account: &crate::account::SignedIn) -> Result<(), String> {
    system::save(
        data,
        &serde_json::to_string(account).map_err(|e| e.to_string())?,
    )
}

pub fn delete(data: &Path) -> Result<(), String> {
    system::delete(data)
}
