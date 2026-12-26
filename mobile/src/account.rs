//! Microsoft sign-in and the owner gate, as docs/microsoft-account.md describes them for the
//! desktop launcher: the device-code flow, Xbox Live, XSTS, the Minecraft services, then the
//! ownership check and the profile. There is no other way to play.
//!
//! The Azure app is the builder's own (docs/forking.md#microsoft-sign-in-in-a-fork):
//! `HORIZON_MSA_CLIENT_ID` at build time. Horizon's own ID is never used here.

use crate::http::{self, Body};
use crate::i18n::{tr, trf};
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCOPE: &str = "XboxLive.signin offline_access";
const MICROSOFT: &str = "Microsoft";
const XBOX: &str = "Xbox Live";
const MINECRAFT: &str = "Minecraft";
/// A Minecraft token with less than this left is renewed before the game starts: it has to last
/// the whole session.
const RENEW_BEFORE: u64 = 3600;
/// How long an "owns the game" answer lets Play start without asking again.
const OWNERSHIP_TRUSTED: u64 = 24 * 3600;

/// The Azure app this build signs in with, if it has one.
pub fn client_id() -> Option<String> {
    let id = option_env!("HORIZON_MSA_CLIENT_ID")?.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

pub fn not_configured() -> String {
    tr("This build has no Microsoft sign-in yet: it needs its own app ID, approved by Mojang.")
}

/// Where the requests go: the real services, or a stand-in in tests.
#[derive(Clone)]
pub struct Endpoints {
    pub microsoft: String,
    pub xbox_user: String,
    pub xsts: String,
    pub minecraft: String,
}

impl Endpoints {
    pub fn live() -> Self {
        Self {
            microsoft: "https://login.microsoftonline.com/consumers/oauth2/v2.0".into(),
            xbox_user: "https://user.auth.xboxlive.com/user/authenticate".into(),
            xsts: "https://xsts.auth.xboxlive.com/xsts/authorize".into(),
            minecraft: "https://api.minecraftservices.com".into(),
        }
    }
}

/// What the player approves in the browser.
#[derive(Clone)]
pub struct DeviceCode {
    pub user_code: String,
    pub verification_uri: String,
    device_code: String,
    interval: u64,
    expires_at: u64,
}

/// The account that plays, with its tokens. No `Debug`: it must never reach a log.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SignedIn {
    pub name: String,
    pub uuid: String,
    refresh_token: String,
    minecraft_token: String,
    minecraft_expires_at: u64,
    xuid: Option<String>,
    owns: bool,
    owns_checked_at: u64,
}

struct Tokens {
    access: String,
    refresh: String,
}

/// Why an account may not play now.
pub enum Refused {
    /// The sign-in no longer works: the player signs in again.
    SignInAgain(String),
    Other(String),
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn device_code(ep: &Endpoints, client_id: &str) -> Result<DeviceCode, String> {
    let url = format!("{}/devicecode", ep.microsoft);
    let form = [("client_id", client_id), ("scope", SCOPE)];
    let (status, v) = http::json("POST", &url, None, Body::Form(&form), MICROSOFT)?;
    let number = |key: &str, default| v.get(key).and_then(Value::as_u64).unwrap_or(default);
    match (status, text(&v, "user_code"), text(&v, "device_code")) {
        (200, Some(user_code), Some(device_code)) => Ok(DeviceCode {
            user_code,
            device_code,
            verification_uri: text(&v, "verification_uri")
                .filter(|uri| uri.starts_with("https://"))
                .unwrap_or_else(|| "https://www.microsoft.com/link".into()),
            interval: number("interval", 5).clamp(1, 60),
            expires_at: now() + number("expires_in", 900).min(3600),
        }),
        _ => Err(oauth_error(&v)),
    }
}

fn oauth_error(v: &Value) -> String {
    tr(match v.get("error").and_then(Value::as_str) {
        Some("authorization_declined") => "Sign-in was declined in the browser.",
        Some("expired_token") => "The sign-in code expired. Start again.",
        Some("invalid_grant") => "Your Microsoft sign-in expired. Sign in again.",
        Some("invalid_client" | "unauthorized_client") => {
            "Microsoft refused this launcher's app registration (client ID)."
        }
        _ => "Microsoft sign-in failed.",
    })
}

fn tokens(status: u16, v: &Value) -> Result<Tokens, String> {
    match (status, text(v, "access_token"), text(v, "refresh_token")) {
        (200, Some(access), Some(refresh)) => Ok(Tokens { access, refresh }),
        _ => Err(oauth_error(v)),
    }
}

/// Waits for the player to approve `code` in the browser, then finishes the sign-in. Ok(None):
/// `cancelled` said stop.
pub fn wait_for_sign_in(
    ep: &Endpoints,
    client_id: &str,
    code: &DeviceCode,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<SignedIn>, String> {
    let url = format!("{}/token", ep.microsoft);
    let form = [
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("client_id", client_id),
        ("device_code", &code.device_code),
    ];
    let mut interval = code.interval;
    loop {
        for _ in 0..interval * 10 {
            if cancelled() {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if now() > code.expires_at {
            return Err(tr("The sign-in code expired. Start again."));
        }
        // No answer: the app may be in the background while the player is in the browser, so the
        // wait goes on.
        let Ok((status, v)) = http::json("POST", &url, None, Body::Form(&form), MICROSOFT) else {
            continue;
        };
        match v.get("error").and_then(Value::as_str) {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                interval = (interval + 5).min(60);
                continue;
            }
            _ if status == 429 || status >= 500 => continue,
            _ => {}
        }
        let microsoft = tokens(status, &v)?;
        let mut account = minecraft_login(ep, microsoft)?;
        return match ask_ownership(ep, &mut account) {
            Ok(()) if account.owns => Ok(Some(account)),
            Ok(()) => Err(does_not_own()),
            Err(Unanswered::Unauthorized) => Err(tr("The Minecraft services refused the sign-in.")),
            Err(Unanswered::Other(e)) => Err(e),
        };
    }
}

fn does_not_own() -> String {
    tr("This account doesn't own Minecraft: Java Edition, or has no Minecraft profile yet.")
}

fn xsts_error(code: u64) -> String {
    let message = match code {
        2148916233 => "This Microsoft account has no Xbox profile yet (error {code}). Sign in once at xbox.com to create one, then try again.",
        2148916235 => "Xbox Live is not available in your country or region (error {code}).",
        2148916236 | 2148916237 => "This account needs adult verification on xbox.com before it can play (error {code}).",
        2148916238 => "This is a child account (error {code}): an adult needs to add it to a Microsoft family.",
        _ => "Xbox Live refused the sign-in (error {code}).",
    };
    trf(message, &[("code", &code.to_string())])
}

/// From Microsoft's tokens to the Minecraft one. The account has no name and owns nothing until
/// [`ask_ownership`].
fn minecraft_login(ep: &Endpoints, microsoft: Tokens) -> Result<SignedIn, String> {
    let post = |url: &str, body: Value, service: &str| {
        http::json("POST", url, None, Body::Json(body), service)
    };
    let refused = || tr("Xbox Live refused the sign-in.");
    let (status, xbl) = post(
        &ep.xbox_user,
        json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={}", microsoft.access),
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT",
        }),
        XBOX,
    )?;
    let xbl_token = text(&xbl, "Token")
        .filter(|_| status == 200)
        .ok_or_else(refused)?;
    let (status, xsts) = post(
        &ep.xsts,
        json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl_token] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT",
        }),
        XBOX,
    )?;
    if let Some(code) = xsts.get("XErr").and_then(Value::as_u64) {
        return Err(xsts_error(code));
    }
    let claims = xsts.pointer("/DisplayClaims/xui/0");
    let user_hash = claims.and_then(|c| text(c, "uhs")).ok_or_else(refused)?;
    let xsts_token = text(&xsts, "Token")
        .filter(|_| status == 200)
        .ok_or_else(refused)?;
    let identity = format!("XBL3.0 x={user_hash};{xsts_token}");
    let (status, mc) = post(
        &format!("{}/authentication/login_with_xbox", ep.minecraft),
        json!({ "identityToken": identity }),
        MINECRAFT,
    )?;
    let token = match (status, text(&mc, "access_token")) {
        (200, Some(token)) => token,
        (403, _) => {
            return Err(tr(
                "Mojang has not approved this launcher's app ID yet, so it can't sign you in.",
            ))
        }
        (429, _) => {
            return Err(tr(
                "Too many sign-ins in a short time. Wait a minute and try again.",
            ))
        }
        _ => return Err(tr("The Minecraft services refused the sign-in.")),
    };
    let lifetime = |v: &Value| v.get("expires_in").and_then(Value::as_u64);
    // A new account's token from `login_with_xbox` names no profile, so online-mode servers answer
    // "Profile not found"; `launcher/login`'s does (launcher/src/account.rs, `minecraft_token`).
    // It is asked second: the first call is the one that says whether Mojang approved the app.
    let named = post(
        &format!("{}/launcher/login", ep.minecraft),
        json!({ "xtoken": identity, "platform": "PC_LAUNCHER" }),
        MINECRAFT,
    );
    let (token, lifetime) = match named {
        Ok((200, v)) if text(&v, "access_token").is_some() => {
            (text(&v, "access_token").unwrap_or(token), lifetime(&v))
        }
        _ => (token, lifetime(&mc)),
    };
    let lifetime = lifetime.unwrap_or(86_400);
    Ok(SignedIn {
        name: String::new(),
        uuid: String::new(),
        refresh_token: microsoft.refresh,
        minecraft_token: token,
        minecraft_expires_at: now() + lifetime.min(7 * 86_400),
        xuid: claims.and_then(|c| text(c, "xid")),
        owns: false,
        owns_checked_at: 0,
    })
}

enum Unanswered {
    Unauthorized,
    Other(String),
}

/// Asks the Minecraft services whether `account` owns the game, and its profile. An account
/// without a profile can't play, so it counts as not owning it.
fn ask_ownership(ep: &Endpoints, account: &mut SignedIn) -> Result<(), Unanswered> {
    let get = |path: &str| {
        let url = format!("{}/{path}", ep.minecraft);
        let token = Some(account.minecraft_token.as_str());
        match http::json("GET", &url, token, Body::None, MINECRAFT) {
            Ok((401, _)) => Err(Unanswered::Unauthorized),
            Ok(answer) => Ok(answer),
            Err(e) => Err(Unanswered::Other(e)),
        }
    };
    let unclear = || Unanswered::Other(tr("Could not check which games this account owns."));
    let (status, v) = get("entitlements/mcstore")?;
    if status != 200 {
        return Err(unclear());
    }
    let mut owns = v.get("items").and_then(Value::as_array).is_some_and(|all| {
        all.iter().any(|item| {
            matches!(
                item.get("name").and_then(Value::as_str),
                Some("game_minecraft" | "product_minecraft")
            )
        })
    });
    if owns {
        let (status, profile) = get("minecraft/profile")?;
        match (status, text(&profile, "id"), text(&profile, "name")) {
            (200, Some(id), Some(name)) => {
                account.uuid = id.replace('-', "").to_lowercase();
                account.name = name;
            }
            (404, ..) => owns = false,
            _ => return Err(unclear()),
        }
    }
    account.owns = owns;
    account.owns_checked_at = now();
    Ok(())
}

fn renew(ep: &Endpoints, client_id: &str, account: &mut SignedIn) -> Result<(), Refused> {
    let url = format!("{}/token", ep.microsoft);
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("refresh_token", account.refresh_token.as_str()),
        ("scope", SCOPE),
    ];
    let (status, v) =
        http::json("POST", &url, None, Body::Form(&form), MICROSOFT).map_err(Refused::Other)?;
    if v.get("error").and_then(Value::as_str) == Some("invalid_grant") {
        return Err(Refused::SignInAgain(oauth_error(&v)));
    }
    let microsoft = tokens(status, &v).map_err(Refused::Other)?;
    // Microsoft may have replaced the refresh token, even if a later service fails.
    account.refresh_token.clone_from(&microsoft.refresh);
    let renewed = minecraft_login(ep, microsoft).map_err(Refused::Other)?;
    account.minecraft_token = renewed.minecraft_token;
    account.minecraft_expires_at = renewed.minecraft_expires_at;
    account.xuid = renewed.xuid;
    Ok(())
}

/// The owner gate, before the game's files are downloaded and before every start. Renews the
/// tokens when they are due and asks again whether `account` owns the game when the last answer is
/// a day old; the caller saves `account` whatever the answer. With no network the last answer
/// stands, so a player who owns the game can still play offline: Ok(false) then says the game
/// starts without a session.
pub fn may_play(
    ep: &Endpoints,
    client_id: Option<&str>,
    account: &mut SignedIn,
) -> Result<bool, Refused> {
    let due = account.minecraft_expires_at <= now() + RENEW_BEFORE;
    let trusted = account.owns
        && now()
            .checked_sub(account.owns_checked_at)
            .is_some_and(|age| age < OWNERSHIP_TRUSTED);
    if trusted && !due {
        return Ok(true);
    }
    let answered = (|| {
        let client_id = client_id.ok_or_else(|| Refused::Other(not_configured()))?;
        if due {
            renew(ep, client_id, account)?;
        }
        let mut asked = ask_ownership(ep, account);
        if !due && matches!(asked, Err(Unanswered::Unauthorized)) {
            renew(ep, client_id, account)?;
            asked = ask_ownership(ep, account);
        }
        asked.map_err(|e| {
            Refused::Other(match e {
                Unanswered::Unauthorized => tr("The Minecraft services refused the sign-in."),
                Unanswered::Other(e) => e,
            })
        })
    })();
    match answered {
        Ok(()) if account.owns => Ok(true),
        Ok(()) => Err(Refused::Other(does_not_own())),
        Err(Refused::Other(_)) if account.owns => Ok(false),
        Err(e) => Err(e),
    }
}

/// Writes the session the game reads once and deletes (`--session-file`), readable by this app
/// only: tokens never go on a command line.
pub fn write_session(dir: &Path, account: &SignedIn) -> Result<PathBuf, String> {
    // Sessions a game never read.
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut name = [0u8; 12];
    getrandom::fill(&mut name).map_err(|e| e.to_string())?;
    let name: String = name.iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("session-{name}.json"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let body = json!({
        "name": account.name,
        "uuid": account.uuid,
        "access_token": account.minecraft_token,
        "user_type": "msa",
        "xuid": account.xuid,
    });
    options
        .open(&path)
        .and_then(|mut file| file.write_all(body.to_string().as_bytes()))
        .map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
impl SignedIn {
    /// An account whose token and ownership answer are `age` seconds old.
    pub(crate) fn sample(owns: bool, age: u64) -> Self {
        Self {
            name: "Alex".into(),
            uuid: "00000000000000000000000000000001".into(),
            refresh_token: "old-refresh".into(),
            minecraft_token: "old-token".into(),
            minecraft_expires_at: (now() + 86_400).saturating_sub(age),
            xuid: None,
            owns,
            owns_checked_at: now().saturating_sub(age),
        }
    }
}
