use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    Directory,
    Archive,
    Text,
    DiskImage,
    Image,
    Audio,
    Video,
    Executable,
    Unknown,
}

impl FileType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Directory => "Répertoire",
            Self::Archive => "Archive",
            Self::Text => "Texte",
            Self::DiskImage => "Image disque",
            Self::Image => "Image",
            Self::Audio => "Audio",
            Self::Video => "Vidéo",
            Self::Executable => "Exécutable",
            Self::Unknown => "Autre",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name: String,
    pub extension: Option<String>,
    pub file_type: FileType,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_directory: bool,
}


pub fn has_executable_magic(path: &std::path::Path, metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
        let Ok(mut f) = std::fs::File::open(path) else { return false; };
        let mut magic = [0u8; 4];
        let Ok(n) = f.read(&mut magic) else { return false; };
        return (n >= 4 && magic == [0x7F, b'E', b'L', b'F']) || (n >= 2 && &magic[..2] == b"#!");
    }
    #[cfg(not(unix))]
    {
        let _ = (path, metadata);
        false
    }
}

impl FileEntry {
    pub fn from_dir_entry(entry: std::fs::DirEntry) -> std::io::Result<Self> {
        let path = entry.path();
        let metadata = entry.metadata()?;
        let is_directory = metadata.is_dir();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let (name, extension) = if is_directory { (file_name, None) } else { split_name_extension(&file_name) };
        let file_type = if is_directory { FileType::Directory } else { let t = crate::detection::detect_type(extension.as_deref()); if t == FileType::Unknown && has_executable_magic(&path, &metadata) { FileType::Executable } else { t } };
        Ok(Self { path, name, extension, file_type, size: if is_directory { 0 } else { metadata.len() }, modified: metadata.modified().ok(), is_directory })
    }

    pub fn from_path(path: PathBuf) -> std::io::Result<Self> {
        let metadata = std::fs::metadata(&path)?;
        let is_directory = metadata.is_dir();
        let file_name = path.file_name()
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());

        let (name, extension) = if is_directory {
            (file_name, None)
        } else {
            split_name_extension(&file_name)
        };

        let file_type = if is_directory {
            FileType::Directory
        } else {
            let t = crate::detection::detect_type(extension.as_deref());
            if t == FileType::Unknown && has_executable_magic(&path, &metadata) { FileType::Executable } else { t }
        };

        Ok(Self {
            path,
            name,
            extension,
            file_type,
            size: if is_directory { 0 } else { metadata.len() },
            modified: metadata.modified().ok(),
            is_directory,
        })
    }

    /// Renvoie l’extension destinée à l’affichage en la relisant depuis le
    /// nom original porté par le chemin. Aucune conversion de casse n’est faite.
    /// Le champ `extension` reste utilisé pour la détection du type et le tri.
    pub fn display_extension(&self) -> Option<String> {
        if self.is_directory {
            return None;
        }
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| split_name_extension(name).1)
            .unwrap_or_else(|| self.extension.clone())
    }
}

pub fn split_name_extension(file_name: &str) -> (String, Option<String>) {
    // Les fichiers cachés tels que ".config" sont considérés sans extension.
    if file_name.starts_with('.') && !file_name[1..].contains('.') {
        return (file_name.to_string(), None);
    }

    let lower = file_name.to_ascii_lowercase();

    // 1. Extensions triples connues (paquets Arch, signatures d archives...)
    for triple in [".pkg.tar.zst", ".pkg.tar.xz", ".pkg.tar.gz", ".tar.gz.sig", ".tar.gz.asc", ".tar.zst.sig", ".tar.xz.sig"] {
        if lower.ends_with(triple) && file_name.len() > triple.len() {
            let split_idx = file_name.len() - triple.len();
            if split_idx > 0 {
                return (file_name[..split_idx].to_string(), Some(file_name[split_idx + 1..].to_string()));
            }
        }
    }

    let Some(last_dot) = file_name.rfind('.') else {
        return (file_name.to_string(), None);
    };
    if last_dot == 0 {
        return (file_name.to_string(), None);
    }

    let stem_candidate = &file_name[..last_dot];
    let last_ext = &file_name[last_dot + 1..];
    let last_lower = last_ext.to_ascii_lowercase();

    let is_known_numeric_ext = matches!(
        last_lower.as_str(),
        "7z" | "mp3" | "mp4" | "m4a" | "m4v" | "m4b" | "3gp" | "3g2"

        | "h264" | "h265" | "x264" | "x265" | "ac3" | "eac3" | "m2ts"
        | "ps1" | "psm1" | "psd1" | "sqlite3" | "db3" | "bz2" | "bzip2"
        | "lz4" | "lzma2" | "wmv9" | "mp2" | "ogg3" | "utf8" | "iso9660"
    );

    if last_ext.is_empty()
        || last_ext.chars().count() > 12
        || last_ext.chars().any(|c| c.is_whitespace())
        || (last_ext.chars().any(|c| c.is_ascii_digit()) && !is_known_numeric_ext)
    {
        return (file_name.to_string(), None);
    }

    // 2. Détection intelligente d une double extension technique (<prev_ext>.<last_ext>)
    if let Some(prev_dot) = stem_candidate.rfind('.') {
        if prev_dot > 0 {
            let prev_ext = &stem_candidate[prev_dot + 1..];
            let prev_lower = prev_ext.to_ascii_lowercase();

            let is_wrapper = matches!(
                last_lower.as_str(),
                "gz" | "zst" | "xz" | "bz2" | "lz4" | "lzma" | "lz" | "lzo" | "br" | "sz" | "z"

                | "map" | "sig" | "asc" | "sha256" | "sha512" | "md5" | "bak" | "orig" | "tmp" | "in"
            );
            let is_known_inner = matches!(
                prev_lower.as_str(),
                "tar" | "sql" | "img" | "iso" | "qcow2" | "vdi" | "adf" | "dms" | "hdf" | "lha"

                | "csv" | "json" | "xml" | "log" | "js" | "mjs" | "cjs" | "css" | "ts" | "rs"
                | "slint" | "desktop" | "service" | "conf" | "zip"
            );
            let is_special_pair = matches!(
                (prev_lower.as_str(), last_lower.as_str()),
                ("d", "ts" | "mts" | "cts")

                | ("min", "js" | "css")
                | ("py", "typed")
                | ("src", "rpm")
            );

            if (is_wrapper && is_known_inner) || is_special_pair {
                return (
                    file_name[..prev_dot].to_string(),
                    Some(file_name[prev_dot + 1..].to_string()),
                );
            }
        }
    }

    (stem_candidate.to_string(), Some(last_ext.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compound_tar_extensions() {
        assert_eq!(split_name_extension("backup.tar.gz"), ("backup".into(), Some("tar.gz".into())));
        assert_eq!(split_name_extension("data.TAR.ZST"), ("data".into(), Some("TAR.ZST".into())));
    }

    #[test]
    fn split_simple_extension() {
        assert_eq!(split_name_extension("Dune.zip"), ("Dune".into(), Some("zip".into())));
    }

    #[test]
    fn dotfile_has_no_extension() {
        assert_eq!(split_name_extension(".config"), (".config".into(), None));
    }

    #[test]
    fn multiple_dots() {
        assert_eq!(split_name_extension("archive.backup.zip"), ("archive.backup".into(), Some("zip".into())));
    }

    #[test]
    fn extension_preserves_original_case() {
        assert_eq!(split_name_extension("README_1.md"), ("README_1".into(), Some("md".into())));
        assert_eq!(split_name_extension("README_2.MD"), ("README_2".into(), Some("MD".into())));
        assert_eq!(split_name_extension("photo.JPG"), ("photo".into(), Some("JPG".into())));
    }

    #[test]
    fn hidden_files_without_another_dot_have_no_extension() {
        assert_eq!(split_name_extension(".MD"), (".MD".into(), None));
        assert_eq!(split_name_extension(".config"), (".config".into(), None));
    }

    #[test]
    fn display_extension_preserves_mixed_case_from_original_path() {
        let entry = FileEntry {
            path: PathBuf::from("/tmp/nouveau.txT"),
            name: "nouveau".into(),
            // Même si une ancienne valeur calculée est erronée, l’affichage
            // repart du nom réel du chemin.
            extension: Some("TXT".into()),
            file_type: FileType::Text,
            size: 0,
            modified: None,
            is_directory: false,
        };
        assert_eq!(entry.display_extension().as_deref(), Some("txT"));
    }

    #[test]
    fn display_extension_keeps_dotfiles_without_extension() {
        let entry = FileEntry {
            path: PathBuf::from("/tmp/.MD"),
            name: ".MD".into(),
            extension: None,
            file_type: FileType::Unknown,
            size: 0,
            modified: None,
            is_directory: false,
        };
        assert_eq!(entry.display_extension(), None);
    }

    #[test]
    fn ignore_version_dots_and_long_suffixes() {
        assert_eq!(split_name_extension("version 1.2  logiciel compta"), ("version 1.2  logiciel compta".into(), None));
        assert_eq!(split_name_extension("logiciel v1.2"), ("logiciel v1.2".into(), None));
        assert_eq!(split_name_extension("version 1.2 fichier plan.xml"), ("version 1.2 fichier plan".into(), Some("xml".into())));
        assert_eq!(split_name_extension("archive.7z"), ("archive".into(), Some("7z".into())));
        assert_eq!(split_name_extension("musique.mp3"), ("musique".into(), Some("mp3".into())));
    }
}
