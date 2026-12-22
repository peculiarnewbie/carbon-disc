use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{CustomPreset, EncodeRequest, EncodeSettings, Error, Result, model::Preset};

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct PresetDocument {
    version: u32,
    presets: Vec<CustomPreset>,
}

#[derive(Debug, Serialize, Deserialize)]
struct QueueDocument {
    version: u32,
    jobs: Vec<EncodeRequest>,
}

/// Choices the GUI restores on the next launch so a regular workflow needs no setup.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub settings: EncodeSettings,
    pub preset: Preset,
    pub custom_preset: Option<String>,
    /// The selected HandBrake "more" preset, if any.
    #[serde(default)]
    pub more_preset: Option<String>,
    pub output_dir: Option<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SessionDocument {
    version: u32,
    session: Session,
}

/// Where the app keeps its documents: the platform's local data folder, a folder of the
/// caller's choosing (tests, scratch runs), or nowhere at all (headless renders).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    root: Option<PathBuf>,
}

impl Store {
    /// `$CARBON_DISC_DATA_DIR` when set, otherwise the platform's local data folder.
    pub fn default_location() -> Result<Self> {
        if let Some(dir) = std::env::var_os("CARBON_DISC_DATA_DIR").filter(|dir| !dir.is_empty()) {
            return Ok(Self::at(PathBuf::from(dir)));
        }
        Ok(Self::at(project_dirs()?.data_local_dir().to_path_buf()))
    }

    #[must_use]
    pub fn at(root: PathBuf) -> Self {
        Self { root: Some(root) }
    }

    /// A store that reads nothing and drops every write.
    #[must_use]
    pub const fn ephemeral() -> Self {
        Self { root: None }
    }

    pub fn load_session(&self) -> Result<Option<Session>> {
        let Some(document) = self.read::<SessionDocument>("session.json")? else {
            return Ok(None);
        };
        validate_version(document.version)?;
        Ok(Some(document.session))
    }

    pub fn save_session(&self, session: &Session) -> Result<()> {
        self.write(
            "session.json",
            &SessionDocument {
                version: SCHEMA_VERSION,
                session: session.clone(),
            },
        )
    }

    pub fn load_presets(&self) -> Result<Vec<CustomPreset>> {
        let Some(document) = self.read::<PresetDocument>("presets.json")? else {
            return Ok(Vec::new());
        };
        validate_version(document.version)?;
        Ok(document.presets)
    }

    pub fn save_presets(&self, presets: &[CustomPreset]) -> Result<()> {
        self.write(
            "presets.json",
            &PresetDocument {
                version: SCHEMA_VERSION,
                presets: presets.to_vec(),
            },
        )
    }

    pub fn load_queue(&self) -> Result<Vec<EncodeRequest>> {
        let Some(document) = self.read::<QueueDocument>("queue.json")? else {
            return Ok(Vec::new());
        };
        validate_version(document.version)?;
        Ok(document.jobs)
    }

    pub fn save_queue(&self, jobs: &[EncodeRequest]) -> Result<()> {
        self.write(
            "queue.json",
            &QueueDocument {
                version: SCHEMA_VERSION,
                jobs: jobs.to_vec(),
            },
        )
    }

    fn read<T: DeserializeOwned>(&self, file_name: &str) -> Result<Option<T>> {
        let Some(root) = &self.root else {
            return Ok(None);
        };
        let path = root.join(file_name);
        if !path.exists() {
            return Ok(None);
        }
        read_json(&path).map(Some)
    }

    fn write<T: Serialize>(&self, file_name: &str, value: &T) -> Result<()> {
        match &self.root {
            Some(root) => write_json(&root.join(file_name), value),
            None => Ok(()),
        }
    }
}

pub fn import_presets(path: &Path) -> Result<Vec<CustomPreset>> {
    let document: PresetDocument = read_json(path)?;
    validate_version(document.version)?;
    Ok(document.presets)
}

pub fn export_presets(path: &Path, presets: &[CustomPreset]) -> Result<()> {
    write_json(
        path,
        &PresetDocument {
            version: SCHEMA_VERSION,
            presets: presets.to_vec(),
        },
    )
}

/// Where the app looks for a downloaded FFmpeg: the platform's local data folder, whatever
/// store the GUI uses, so a scratch data dir doesn't hide an installed copy.
pub fn tools_dir() -> Result<PathBuf> {
    Ok(project_dirs()?.data_local_dir().join("tools"))
}

fn project_dirs() -> Result<ProjectDirs> {
    ProjectDirs::from("org", "CarbonDisc", "Carbon Disc").ok_or_else(|| {
        Error::InvalidRequest("the operating system has no application data directory".into())
    })
}

fn validate_version(version: u32) -> Result<()> {
    if version == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(Error::InvalidRequest(format!(
            "unsupported data schema version {version}"
        )))
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(value)?)?;
    #[cfg(windows)]
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_round_trips_and_an_ephemeral_one_keeps_nothing() {
        let dir = std::env::temp_dir().join(format!("carbon-disc-store-{}", std::process::id()));
        let store = Store::at(dir.clone());
        let preset = CustomPreset {
            name: "Mine".into(),
            description: String::new(),
            settings: crate::EncodeSettings::default(),
        };
        store
            .save_presets(std::slice::from_ref(&preset))
            .expect("save presets");
        assert_eq!(
            store.load_presets().expect("load presets"),
            vec![preset.clone()]
        );
        let _ = std::fs::remove_dir_all(dir);

        let ephemeral = Store::ephemeral();
        ephemeral.save_presets(&[preset]).expect("ephemeral save");
        assert!(ephemeral.load_presets().expect("ephemeral load").is_empty());
    }

    #[test]
    fn rejects_future_schema_versions() {
        assert!(validate_version(SCHEMA_VERSION + 1).is_err());
    }

    #[test]
    fn preset_document_round_trips() {
        let document = PresetDocument {
            version: SCHEMA_VERSION,
            presets: vec![CustomPreset {
                name: "My preset".into(),
                description: "Test".into(),
                settings: crate::EncodeSettings::default(),
            }],
        };
        let bytes = serde_json::to_vec(&document).expect("serialize preset document");
        let restored: PresetDocument =
            serde_json::from_slice(&bytes).expect("deserialize preset document");
        assert_eq!(restored.presets, document.presets);
    }
}
