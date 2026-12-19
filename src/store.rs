//! What survives a restart: server + username in a config file, the session token in the OS keychain.
//! The password is never stored.
use serde::{Deserialize, Serialize};
use std::{fs, io, path::{Path, PathBuf}};

#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Config {
    pub server: String,
    pub username: String,
    pub stay_signed_in: bool,
    /// Desktop notifications for DMs and mentions.
    #[serde(default = "yes")]
    pub notifications: bool,
    /// The last sign-in used a personal access token (not a password), so a saved token must not be revoked on sign-out.
    #[serde(default)]
    pub token_login: bool,
}

fn yes() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self { server: String::new(), username: String::new(), stay_signed_in: true, notifications: true, token_login: false }
    }
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("matterless").join("config.json"))
}

impl Config {
    pub fn load() -> Self {
        path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path().ok_or("no config folder on this system")?;
        self.save_to(&p).map_err(|e| format!("could not save settings: {e}"))
    }

    fn load_from(p: &Path) -> Self {
        fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn save_to(&self, p: &Path) -> io::Result<()> {
        if let Some(d) = p.parent() {
            let mut b = fs::DirBuilder::new();
            b.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(d)?;
        }
        // Write a temp file then rename, so a crash never leaves half a file; owner-only on unix.
        let tmp = p.with_extension("json.tmp");
        let _ = fs::remove_file(&tmp); // so a stale file with looser permissions is never reused
        {
            use std::io::Write;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let mut f = opts.open(&tmp)?;
            f.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
            f.sync_all()?; // flushed before the rename, so a power cut cannot leave an empty file
        }
        fs::rename(tmp, p)
    }
}

fn entry(server: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("matterless", server)
}

/// What the keychain holds is `pat:<token>` or `tok:<token>`, so the kind of credential is stored together with the secret and the two
/// can never disagree. A bare value (saved by an earlier version) is a session token.
fn encode(token: &str, pat: bool) -> String {
    format!("{}:{token}", if pat { "pat" } else { "tok" })
}

fn decode(stored: &str) -> (String, bool) {
    match stored.split_once(':') {
        Some(("pat", t)) => (t.to_string(), true),
        Some(("tok", t)) => (t.to_string(), false),
        _ => (stored.to_string(), false),
    }
}

/// `Ok(None)` when nothing is saved; `Err` when the keychain itself failed (locked, denied, unavailable).
/// On success: the token and whether it is a personal access token.
pub fn token_get(server: &str) -> Result<Option<(String, bool)>, String> {
    match entry(server).and_then(|e| e.get_password()) {
        Ok(t) => Ok(Some(decode(&t))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("could not read your saved sign-in from the keychain: {e}")),
    }
}

pub fn token_set(server: &str, token: &str, pat: bool) -> Result<(), String> {
    entry(server).and_then(|e| e.set_password(&encode(token, pat))).map_err(|e| format!("could not save your sign-in to the keychain: {e}"))
}

/// A missing entry counts as success.
pub fn token_clear(server: &str) -> Result<(), String> {
    match entry(server).and_then(|e| e.delete_credential()) {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("could not remove your saved sign-in from the keychain: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keychain_value_carries_its_kind() {
        assert_eq!(decode(&encode("abc:def", true)), ("abc:def".to_string(), true));
        assert_eq!(decode(&encode("abc", false)), ("abc".to_string(), false));
        assert_eq!(decode("legacybare"), ("legacybare".to_string(), false)); // saved before the prefix existed
        assert_eq!(decode("pat:"), (String::new(), true));
    }

    #[test]
    fn config_round_trips_and_defaults_when_missing_or_corrupt() {
        let dir = std::env::temp_dir().join(format!("matterless-test-{}", std::process::id()));
        let file = dir.join("nested").join("config.json");
        assert_eq!(Config::load_from(&file), Config::default()); // missing file
        let c = Config { server: "https://chat.example.com".into(), username: "tj".into(), stay_signed_in: false, notifications: false, token_login: true };
        c.save_to(&file).unwrap();
        assert_eq!(Config::load_from(&file), c);
        // a config written before notifications existed still loads, with alerts on
        fs::write(&file, r#"{"server":"https://x","username":"u","stay_signed_in":true}"#).unwrap();
        assert!(Config::load_from(&file).notifications);
        assert!(!Config::load_from(&file).token_login);
        fs::write(&file, "not json").unwrap();
        assert_eq!(Config::load_from(&file), Config::default()); // corrupt file
        let _ = fs::remove_dir_all(dir);
    }
}
