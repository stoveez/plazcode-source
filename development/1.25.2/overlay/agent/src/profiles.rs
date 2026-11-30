//! Local profile selection and read-only import of identities from older releases.
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, RwLock},
};

use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::aead;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{preferences::write_atomic, profile_paths};

pub static ACCESS: once_cell::sync::Lazy<tokio::sync::RwLock<()>> =
    once_cell::sync::Lazy::new(|| tokio::sync::RwLock::new(()));

const GUEST_ID: &str = "00000000-0000-0000-0000-000000000001";
const DEFAULT_ID: &str = "00000000-0000-0000-0000-000000000002";
const LEGACY_ITEMS: &[&str] = &[
    "memory.json",
    "shared-learning.json",
    "skills.json",
    "skills.json.backup",
    "skill-files",
    "vault-settings.json",
    "checkpoints.json",
    "chat-history.json",
    "creations.json",
    "toolkit",
    "Vault",
    "engram",
    "templates",
    "telemetry.json",
    "workshop-state.json",
    "provider-pacing.json",
    "byok-key.bin",
    "byok-platforms.json",
    "byok-chats.json",
];

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    username: String,
    #[serde(default)]
    ui_migrated: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Registry {
    #[serde(default)]
    profiles: BTreeMap<String, Saved>,
    first_profile: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Active {
    pub id: String,
    pub username: String,
    pub epoch: String,
    pub migrate_ui: bool,
    pub owns_legacy_data: bool,
}

pub struct Manager {
    root: PathBuf,
    legacy_settings: PathBuf,
    first: Option<String>,
    saved: RwLock<BTreeMap<String, Saved>>,
    active: RwLock<Option<Active>>,
}

impl Manager {
    pub fn disabled() -> Self {
        Self {
            root: PathBuf::new(),
            legacy_settings: PathBuf::new(),
            first: None,
            saved: RwLock::new(BTreeMap::new()),
            active: RwLock::new(None),
        }
    }

    pub fn load(headless: bool) -> Result<Self> {
        let manager = Self::load_from(
            profile_paths::legacy_data_root(),
            profile_paths::legacy_settings_path(),
            headless,
        )?;
        let selected = manager
            .active()
            .map(|profile| manager.path(&profile.id))
            .transpose()?;
        profile_paths::initialize(selected.is_some());
        if let Some(path) = selected {
            profile_paths::select(Some(path));
        }
        Ok(manager)
    }

    fn load_from(root: PathBuf, legacy_settings: PathBuf, headless: bool) -> Result<Self> {
        let local_file = root.join("local-profiles.v1.json");
        let local = read_small(&local_file, 1024 * 1024)
            .and_then(|raw| serde_json::from_str::<Registry>(&raw).ok());
        let has_local_registry = local.is_some();
        let legacy = local.unwrap_or_else(|| read_legacy_registry(&root));
        let mut saved = legacy.profiles;
        saved.retain(|id, _| profile_paths::valid_id(id));
        let first = if has_local_registry {
            legacy.first_profile
        } else {
            read_small(&root.join("first-profile"), 64)
                .map(|id| id.trim().to_owned())
                .filter(|id| profile_paths::valid_id(id))
                .or(legacy.first_profile)
        }
        .filter(|id| profile_paths::valid_id(id));
        if let Some(id) = &first {
            saved
                .entry(id.clone())
                .or_insert_with(|| recovered_profile(id));
        }
        let profile_dir = root.join("profiles");
        if let Ok(meta) = fs::symlink_metadata(&profile_dir) {
            anyhow::ensure!(meta.is_dir(), "Profile storage must be a directory");
        }
        match fs::read_dir(&profile_dir) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry?;
                    let Some(id) = entry
                        .file_name()
                        .into_string()
                        .ok()
                        .filter(|id| profile_paths::valid_id(id))
                    else {
                        continue;
                    };
                    if !entry.file_type()?.is_dir() {
                        saved.remove(&id);
                        continue;
                    }
                    let entry_saved = saved
                        .entry(id.clone())
                        .or_insert_with(|| recovered_profile(&id));
                    if let Some(name) = read_small(&entry.path().join("local-profile-name"), 128)
                        .filter(|name| !name.trim().is_empty())
                    {
                        entry_saved.username = name;
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if saved.is_empty() && headless {
            return Ok(Self::disabled());
        }

        // Existing Guest data gets its original ID. If the machine also has
        // pre-profile data, expose it in a separate profile without mixing the two.
        let guest_only = saved.len() == 1 && saved.contains_key(GUEST_ID);
        let has_legacy_data = legacy_settings.is_file()
            || legacy_settings.with_file_name("config.json").is_file()
            || LEGACY_ITEMS.iter().any(|name| root.join(name).exists());
        let first = if saved.is_empty() || (guest_only && has_legacy_data) {
            saved.insert(DEFAULT_ID.into(), recovered_profile(DEFAULT_ID));
            Some(DEFAULT_ID.into())
        } else {
            first.filter(|id| saved.contains_key(id))
        };
        // Earlier releases kept no last-open profile preference. Prefer the
        // original workspace when it is known, then an existing local profile.
        let chosen = read_small(&root.join("last-local-profile"), 64)
            .filter(|id| saved.contains_key(id))
            .or_else(|| guest_only.then(|| GUEST_ID.into()))
            .or_else(|| first.clone())
            .or_else(|| saved.keys().find(|id| id.as_str() != GUEST_ID).cloned())
            .or_else(|| saved.keys().next().cloned())
            .context("No local profile is available")?;
        if !has_local_registry {
            let registry = Registry {
                profiles: saved.clone(),
                first_profile: first.clone(),
            };
            write_atomic(&local_file, &serde_json::to_vec(&registry)?)?;
        }
        let manager = Self {
            root,
            legacy_settings,
            first,
            saved: RwLock::new(saved),
            active: RwLock::new(None),
        };
        let active = manager.prepare(&chosen)?;
        if !has_local_registry {
            manager.remember(&active)?;
        }
        manager.activate(active);
        Ok(manager)
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        anyhow::ensure!(profile_paths::valid_id(id), "Invalid profile identifier");
        Ok(self.root.join("profiles").join(id))
    }

    pub fn required(&self) -> bool {
        !self.root.as_os_str().is_empty()
    }

    pub fn active(&self) -> Option<Active> {
        self.active
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn has_saved(&self, id: &str) -> bool {
        self.saved
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(id)
    }

    pub fn portal(&self) -> Value {
        let saved = self.saved.read().unwrap_or_else(|e| e.into_inner());
        let profiles: Vec<_> = saved
            .iter()
            .map(|(id, profile)| {
                json!({
                    "id": id, "username": profile.username,
                })
            })
            .collect();
        json!({"enabled": self.required(), "profiles": profiles, "active": self.active()})
    }

    pub fn create(&self, name: &str) -> Result<String> {
        let name = name.trim();
        anyhow::ensure!(
            !name.is_empty() && name.chars().count() <= 32 && !name.chars().any(char::is_control),
            "Enter a profile name of up to 32 characters."
        );
        let mut bytes = random::<16>()?;
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let text = hex(&bytes);
        let id = format!(
            "{}-{}-{}-{}-{}",
            &text[..8],
            &text[8..12],
            &text[12..16],
            &text[16..20],
            &text[20..]
        );
        let path = self.path(&id)?;
        // Publish the name and directory together so a failed creation leaves
        // the current profile intact and cannot surface a half-created profile.
        create_profile_dir(&path, |staging| {
            fs::write(staging.join("local-profile-name"), name)?;
            fs::write(staging.join(".profile-ready"), b"1")?;
            Ok(())
        })?;
        self.saved
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                id.clone(),
                Saved {
                    username: name.into(),
                    ui_migrated: false,
                },
            );
        Ok(id)
    }

    pub fn prepare(&self, id: &str) -> Result<Active> {
        let saved = self
            .saved
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
            .context("Choose a saved profile.")?;
        let path = self.path(id)?;
        let owns_legacy_data = self.first.as_deref() == Some(id) || id == DEFAULT_ID;
        migrate_from(&path, owns_legacy_data, &self.root, &self.legacy_settings)?;
        Ok(Active {
            id: id.into(),
            username: saved.username,
            epoch: hex(&random::<16>()?),
            migrate_ui: owns_legacy_data
                && !saved.ui_migrated
                && !path.join(".desktop-ui-migrated").is_file(),
            owns_legacy_data,
        })
    }

    pub fn remember(&self, profile: &Active) -> Result<()> {
        write_atomic(&self.root.join("last-local-profile"), profile.id.as_bytes())?;
        Ok(())
    }

    pub fn activate(&self, profile: Active) {
        *self.active.write().unwrap_or_else(|e| e.into_inner()) = Some(profile);
    }

    pub fn acknowledge_ui(&self, id: &str) -> Result<()> {
        write_atomic(&self.path(id)?.join(".desktop-ui-migrated"), b"1")?;
        if let Some(active) = self
            .active
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            active.migrate_ui = false;
        }
        Ok(())
    }
}

fn recovered_profile(id: &str) -> Saved {
    let username = match id {
        GUEST_ID => "Guest".into(),
        DEFAULT_ID => "PlazCode".into(),
        _ => format!("Profile {}", &id[..8]),
    };
    Saved {
        username,
        ui_migrated: false,
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes)
        .map_err(|error| anyhow::anyhow!("Could not generate a profile ID: {error}"))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn read_small(path: &Path, limit: u64) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    fs::read_to_string(path).ok()
}

#[derive(Deserialize)]
struct Envelope {
    version: u32,
    nonce: String,
    ciphertext: String,
}

fn read_legacy_registry(root: &Path) -> Registry {
    let key_path = root.join("accounts-local-key");
    let Ok(meta) = fs::symlink_metadata(&key_path) else {
        return Registry::default();
    };
    if !meta.is_file() || meta.len() != 32 {
        return Registry::default();
    }
    let Ok(bytes) = fs::read(key_path) else {
        return Registry::default();
    };
    let Ok(key) = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes) else {
        return Registry::default();
    };
    let key = aead::LessSafeKey::new(key);
    for name in ["accounts.v1.json", "accounts.v1.backup"] {
        if let Some(registry) = read_small(&root.join(name), 1024 * 1024)
            .and_then(|raw| open_legacy_registry(&raw, &key))
        {
            return registry;
        }
    }
    Registry::default()
}

fn open_legacy_registry(raw: &str, key: &aead::LessSafeKey) -> Option<Registry> {
    let envelope: Envelope = serde_json::from_str(raw).ok()?;
    if envelope.version != 1
        || envelope.nonce.len() != 24
        || !envelope.nonce.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let mut nonce = [0; 12];
    for (i, byte) in nonce.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&envelope.nonce[i * 2..i * 2 + 2], 16).ok()?;
    }
    let mut bytes = STANDARD.decode(envelope.ciphertext).ok()?;
    let clear = key
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(b"PlazCode remembered profiles v1"),
            &mut bytes,
        )
        .ok()?;
    // Only names and the legacy UI-copy flag are deserialized. Session and
    // reset tokens stay in the old encrypted files for rollback.
    serde_json::from_slice(clear).ok()
}

fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(source)?;
    anyhow::ensure!(
        !meta.file_type().is_symlink(),
        "Existing profile data contains a symbolic link; the original has been kept"
    );
    if meta.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else if meta.is_file() {
        fs::copy(source, target)?;
    }
    Ok(())
}

fn create_profile_dir(path: &Path, populate: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let parent = path.parent().context("Missing profile directory")?;
    fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".local-profile-{}", hex(&random::<8>()?)));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&staging)?;
    let result = populate(&staging).and_then(|()| {
        if path.exists() {
            // Recover interrupted migrations without replacing any user files.
            for entry in fs::read_dir(&staging)? {
                let entry = entry?;
                let target = path.join(entry.file_name());
                if entry.file_name() != ".profile-ready" && !target.exists() {
                    fs::rename(entry.path(), target)?;
                }
            }
            fs::rename(staging.join(".profile-ready"), path.join(".profile-ready"))?;
            fs::remove_dir_all(&staging)?;
        } else {
            fs::rename(&staging, path)?;
        }
        Ok(())
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn migrate_from(path: &Path, first: bool, legacy: &Path, settings: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => anyhow::ensure!(meta.is_dir(), "Profile data must be a directory"),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if path.join(".profile-ready").is_file() {
        return Ok(());
    }
    create_profile_dir(path, |staging| {
        if first {
            for name in LEGACY_ITEMS {
                let source = legacy.join(name);
                if source.exists() {
                    copy_tree(&source, &staging.join(name))?;
                }
            }
            if settings.is_file() {
                copy_tree(settings, &staging.join("plazcode-settings.json"))?;
            }
            if let Some(config) = settings
                .parent()
                .map(|parent| parent.join("config.json"))
                .filter(|file| file.is_file())
            {
                copy_tree(&config, &staging.join("config.json"))?;
            }
        }
        fs::write(staging.join(".profile-ready"), b"1")?;
        Ok(())
    })
}

/// Studio callbacks do not carry browser headers. Give every dispatched command
/// a profile-bound wire ID, then restore the caller ID only for the same session.
#[derive(Default)]
pub struct ResultRoutes {
    next: std::sync::atomic::AtomicU64,
    entries: std::sync::Mutex<BTreeMap<String, (String, String)>>,
}
impl ResultRoutes {
    pub fn issue(&self, epoch: &str, id: &str) -> String {
        let wire = format!("pc-{epoch}-{}", self.next.fetch_add(1, Ordering::Relaxed));
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= 512 {
            entries.clear();
        }
        entries.insert(wire.clone(), (epoch.into(), id.into()));
        wire
    }
    pub fn consume(&self, epoch: &str, wire: &str) -> Option<String> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(wire)
            .and_then(|(owner, id)| (owner == epoch).then_some(id))
    }
    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}
#[cfg(test)]
mod result_route_tests {
    use super::*;
    #[test]
    fn late_studio_results_cannot_reach_a_new_profile_even_with_reused_caller_ids() {
        let routes = ResultRoutes::default();
        let old = routes.issue("old-session", "p-1");
        routes.clear();
        let new = routes.issue("new-session", "p-1");
        assert_ne!(old, new);
        assert_eq!(routes.consume("new-session", &old), None);
        assert_eq!(routes.consume("new-session", &new), Some("p-1".into()));
        assert_eq!(routes.consume("new-session", &new), None);
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    const EXISTING_ID: &str = "12345678-1234-4234-8234-123456789abc";

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "plazcode-profile-test-{}",
                hex(&random::<8>().unwrap())
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keeps_guest_separate_and_migrates_pre_profile_data_on_demand() {
        let dir = Scratch::new();
        let root = &dir.0;
        let guest = root.join("profiles").join(GUEST_ID);
        fs::create_dir_all(&guest).unwrap();
        fs::write(guest.join(".profile-ready"), b"1").unwrap();
        fs::write(guest.join("memory.json"), b"guest data").unwrap();
        fs::write(root.join("memory.json"), b"earlier data").unwrap();
        let settings = root.join("old-settings.json");
        fs::write(&settings, b"old settings").unwrap();

        let manager = Manager::load_from(root.clone(), settings.clone(), false).unwrap();
        assert_eq!(manager.active().unwrap().id, GUEST_ID);
        let profile = manager.prepare(DEFAULT_ID).unwrap();
        assert!(profile.owns_legacy_data && profile.migrate_ui);
        let output = root.join("profiles").join(DEFAULT_ID);
        assert_eq!(
            fs::read(output.join("plazcode-settings.json")).unwrap(),
            b"old settings"
        );
        assert_eq!(
            fs::read(output.join("memory.json")).unwrap(),
            b"earlier data"
        );
        assert_eq!(fs::read(guest.join("memory.json")).unwrap(), b"guest data");
        assert_eq!(fs::read(root.join("memory.json")).unwrap(), b"earlier data");

        fs::write(output.join("memory.json"), b"new edits").unwrap();
        manager.remember(&profile).unwrap();
        manager.activate(profile);
        manager.acknowledge_ui(DEFAULT_ID).unwrap();
        let reopened = Manager::load_from(root.clone(), settings, false)
            .unwrap()
            .active()
            .unwrap();
        assert_eq!(reopened.id, DEFAULT_ID);
        assert!(!reopened.migrate_ui);
        assert_eq!(fs::read(output.join("memory.json")).unwrap(), b"new edits");
    }

    #[test]
    fn recovers_profile_folder_without_the_encrypted_registry() {
        let dir = Scratch::new();
        let root = &dir.0;
        let folder = root.join("profiles").join(EXISTING_ID);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("skills.json"), b"saved skills").unwrap();
        fs::write(root.join("accounts.v1.json"), b"broken registry").unwrap();
        let manager =
            Manager::load_from(root.clone(), root.join("missing-settings"), false).unwrap();
        assert_eq!(manager.active().unwrap().id, EXISTING_ID);
        assert_eq!(
            fs::read(folder.join("skills.json")).unwrap(),
            b"saved skills"
        );
        assert_eq!(
            fs::read(root.join("accounts.v1.json")).unwrap(),
            b"broken registry"
        );
        assert!(manager.prepare("../other").is_err());
    }

    #[test]
    fn fresh_desktop_starts_locally_and_headless_keeps_legacy_paths() {
        let dir = Scratch::new();
        let root = &dir.0;
        let settings = root.join("settings.json");
        let headless = Manager::load_from(root.clone(), settings.clone(), true).unwrap();
        assert!(!headless.required());
        assert!(headless.active().is_none());
        let desktop = Manager::load_from(root.clone(), settings, false).unwrap();
        assert_eq!(desktop.active().unwrap().id, DEFAULT_ID);
        assert!(root
            .join("profiles")
            .join(DEFAULT_ID)
            .join(".profile-ready")
            .is_file());
        assert!(!root.join("accounts-local-key").exists());
    }
}
