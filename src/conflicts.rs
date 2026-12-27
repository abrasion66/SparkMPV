//! Gestion persistante des conflits de fichiers.
//!
//! Le registre est stocké dans le dossier de destination sous un nom caché
//! (sur les systèmes qui utilisent le préfixe '.') et peut contenir plusieurs
//! opérations. Les chemins sont conservés tels quels : aucun fichier source
//! ou destination n'est modifié par l'enregistrement.
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const REGISTRY_FILE: &str = ".filemaster-conflicts.json";
/// Décision commune utilisée par les transferts classiques et l’extraction ZIP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictChoice { Overwrite, Skip, Rename, Defer, Cancel, Manual(String) }


#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStatus { Pending, Resolved, SourceMissing, DestinationMissing, Changed }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConflictRecord {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub file_name: String,
    pub added_unix: u64,
    pub source_size: Option<u64>,
    pub destination_size: Option<u64>,
    pub source_modified_unix: Option<u64>,
    pub destination_modified_unix: Option<u64>,
    pub status: ConflictStatus,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ConflictRegistry {
    pub format_version: u32,
    pub records: Vec<ConflictRecord>,
}

pub fn registry_path(destination_folder: &Path) -> PathBuf {
    destination_folder.join(REGISTRY_FILE)
}

fn modified_unix(path: &Path) -> Option<u64> {
    fs::metadata(path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}
fn size(path: &Path) -> Option<u64> { fs::metadata(path).ok().map(|m| m.len()) }
fn stamp() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() }

impl ConflictRegistry {
    pub fn load(folder: &Path) -> io::Result<Self> {
        let path = registry_path(folder);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self { format_version: 1, records: Vec::new() }),
            Err(e) => Err(e),
        }
    }

    pub fn add(&mut self, source: PathBuf, destination: PathBuf) -> bool {
        if self.records.iter().any(|r| r.source == source && r.destination == destination && r.status == ConflictStatus::Pending) {
            return false;
        }
        let file_name = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let id = format!("{:x}-{:x}", stamp(), self.records.len());
        self.records.push(ConflictRecord {
            id, source_size: size(&source), destination_size: size(&destination),
            source_modified_unix: modified_unix(&source), destination_modified_unix: modified_unix(&destination),
            source, destination, file_name, added_unix: stamp(), status: ConflictStatus::Pending,
        });
        true
    }

    pub fn save_atomic(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let target = registry_path(folder);
        let temporary = target.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
        fs::write(&temporary, bytes)?;
        #[cfg(windows)]
        if target.exists() { fs::remove_file(&target)?; }
        fs::rename(temporary, target)
    }

    pub fn refresh_statuses(&mut self) {
        for item in &mut self.records {
            if item.status != ConflictStatus::Pending { continue; }
            if !item.source.exists() { item.status = ConflictStatus::SourceMissing; }
            else if !item.destination.exists() { item.status = ConflictStatus::DestinationMissing; }
            else if size(&item.source) != item.source_size || size(&item.destination) != item.destination_size
                || modified_unix(&item.source) != item.source_modified_unix
                || modified_unix(&item.destination) != item.destination_modified_unix {
                item.status = ConflictStatus::Changed;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameStyle { Suffix, Prefix, Parentheses, CustomPrefix(String) }

/// Produit le premier nom libre sans jamais écraser un élément existant.
pub fn available_renamed_path(original: &Path, style: &RenameStyle) -> io::Result<PathBuf> {
    let parent = original.parent().unwrap_or_else(|| Path::new("."));
    let file = original.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Nom de fichier invalide"))?.to_string_lossy();
    let (stem, extension) = crate::file_entry::split_name_extension(file.as_ref());
    for number in 1u64..=u64::MAX {
        let candidate_name = match style {
            RenameStyle::Suffix => format!("{stem}_{number}"),
            RenameStyle::Prefix => format!("_{number}_{stem}"),
            RenameStyle::Parentheses => format!("{stem} ({number})"),
            RenameStyle::CustomPrefix(prefix) => format!("{prefix}{number}_{stem}"),
        };
        let candidate_name = match &extension { Some(ext) => format!("{candidate_name}.{ext}"), None => candidate_name };
        let candidate = parent.join(candidate_name);
        if fs::symlink_metadata(&candidate).is_err() { return Ok(candidate); }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "Aucun nom libre disponible"))
}

/// Parcourt deux arborescences et collecte les chemins qui se chevauchent.
/// Les dossiers communs sont parcourus récursivement ; les fichiers sont
/// enregistrés lorsqu'un élément de même chemin existe des deux côtés.
pub fn collect_conflicts(source: &Path, destination: &Path, output: &mut Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
    let source_meta = fs::symlink_metadata(source)?;
    if fs::symlink_metadata(destination).is_err() { return Ok(()); }
    if source_meta.is_dir() && !source_meta.file_type().is_symlink() {
        let destination_meta = fs::symlink_metadata(destination)?;
        if !destination_meta.is_dir() || destination_meta.file_type().is_symlink() {
            output.push((source.to_path_buf(), destination.to_path_buf()));
            return Ok(());
        }
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            collect_conflicts(&entry.path(), &destination.join(entry.file_name()), output)?;
        }
    } else {
        output.push((source.to_path_buf(), destination.to_path_buf()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_name_is_hidden_and_stable() {
        assert_eq!(REGISTRY_FILE, ".filemaster-conflicts.json");
    }
    #[test]
    fn rename_styles_keep_extension() {
        let root = std::env::temp_dir().join(format!("fm-conflict-test-{}", stamp()));
        fs::create_dir_all(&root).unwrap();
        let original = root.join("photo.jpg");
        fs::write(&original, b"x").unwrap();
        assert_eq!(available_renamed_path(&original, &RenameStyle::Suffix).unwrap().file_name().unwrap(), "photo_1.jpg");
        assert_eq!(available_renamed_path(&original, &RenameStyle::Prefix).unwrap().file_name().unwrap(), "_1_photo.jpg");
        assert_eq!(available_renamed_path(&original, &RenameStyle::Parentheses).unwrap().file_name().unwrap(), "photo (1).jpg");
        let _ = fs::remove_dir_all(root);
    }
}
