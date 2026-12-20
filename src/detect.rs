use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Inspecte les octets d'en-tête (magic bytes) d'un fichier pour déterminer
/// son vrai format multimédia indépendamment de son extension.
pub fn detect_media_format(path: &Path) -> Option<&'static str> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 1084];
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(read) => n += read,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    if n < 4 {
        return None;
    }
    let h = &buf[..n];

    // 1. Matroska / WebM (EBML : 1A 45 DF A3)
    if h.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        if find_subslice(&h[..n.min(64)], b"webm") {
            return Some("WEBM");
        }
        return Some("MKV");
    }

    // 2. Conteneur ISO Base Media : MP4 / MOV / M4V / 3GP ("ftyp" à l'offset 4)
    if n >= 12 && &h[4..8] == b"ftyp" {
        let brand = &h[8..12];
        if brand == b"qt  " {
            return Some("MOV");
        }
        if brand.starts_with(b"3g") {
            return Some("3GP");
        }
        if brand == b"M4A " {
            return Some("M4A");
        }
        return Some("MP4");
    }

    // 3. RIFF : AVI ou WAV ("RIFF" .... "AVI " / "WAVE")
    if n >= 12 && &h[0..4] == b"RIFF" {
        if &h[8..12] == b"AVI " {
            return Some("AVI");
        }
        if &h[8..12] == b"WAVE" {
            return Some("WAV");
        }
    }

    // 4. MPEG Program Stream (00 00 01 BA ou 00 00 01 B3)
    if h.starts_with(&[0x00, 0x00, 0x01, 0xBA]) || h.starts_with(&[0x00, 0x00, 0x01, 0xB3]) {
        return Some("MPEG");
    }

    // 5. MPEG Transport Stream (octet de synchro 0x47)
    if n >= 377 && h[0] == 0x47 && h[188] == 0x47 && h[376] == 0x47 {
        return Some("TS");
    }

    // 6. FLV (Flash Video : "FLV")
    if h.starts_with(b"FLV") {
        return Some("FLV");
    }

    // 7. ASF / WMV / WMA (30 26 B2 75 8E 66 CF 11)
    if n >= 8 && h.starts_with(&[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11]) {
        return Some("WMV");
    }

    // 8. Ogg / OGV / Opus ("OggS")
    if h.starts_with(b"OggS") {
        return Some("OGG");
    }

    // 9. FLAC ("fLaC")
    if h.starts_with(b"fLaC") {
        return Some("FLAC");
    }

    // 10. MP3 (Tag ID3v2 or MPEG Audio frame sync FF Ex/Fx; respect .flac/.m4a/.aac extension if ID3-tagged)
    if h.starts_with(b"ID3") {
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("flac") {
                return Some("FLAC");
            }
            if ext.eq_ignore_ascii_case("wav") {
                return Some("WAV");
            }
            if ext.eq_ignore_ascii_case("aac") {
                return Some("M4A");
            }
        }
        return Some("MP3");
    }
    if h[0] == 0xFF && (h[1] & 0xE0) == 0xE0 && (h[1] & 0x06) != 0x00 {
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("aac") {
                return Some("M4A");
            }
        }
        return Some("MP3");
    }
    // 11. Tracker module formats with explicit magic bytes (XM, IT, S3M, ProTracker/FastTracker MOD)
if h.starts_with(b"Extended Module:") {
    return Some("XM");
}
if h.starts_with(b"IMPM") {
    return Some("IT");
}
if n >= 48 && &h[44..48] == b"SCRM" {
    return Some("S3M");
}
if n >= 1084 {
    let mod_sig = &h[1080..1084];
    if matches!(
        mod_sig,
        b"M.K." | b"M!K!" | b"FLT4" | b"FLT8" | b"4CHN" | b"6CHN" | b"8CHN" | b"16CH" | b"32CH" | b"CD81" | b"OCTA"
    ) {
        return Some("MOD");
    }
}

// 12. Extension fallback for legacy Amiga 15-sample .mod files, padded audio files, and library saves
if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
    if ext.eq_ignore_ascii_case("mp3") {
        return Some("MP3");
    }
    if ext.eq_ignore_ascii_case("flac") {
        return Some("FLAC");
    }
    if ext.eq_ignore_ascii_case("ogg") || ext.eq_ignore_ascii_case("opus") {
        return Some("OGG");
    }
    if ext.eq_ignore_ascii_case("wav") {
        return Some("WAV");
    }
    if ext.eq_ignore_ascii_case("m4a") || ext.eq_ignore_ascii_case("aac") || ext.eq_ignore_ascii_case("alac") {
        return Some("M4A");
    }
    if ext.eq_ignore_ascii_case("mod") {
        return Some("MOD");
    }
    if ext.eq_ignore_ascii_case("xm") {
        return Some("XM");
    }
    if ext.eq_ignore_ascii_case("it") {
        return Some("IT");
    }
    if ext.eq_ignore_ascii_case("s3m") {
        return Some("S3M");
    }
    if ext.eq_ignore_ascii_case("sav") {
        return Some("LIB");
    }
}

None
}
/// Retourne le point de montage virtuel de la bibliothèque (backed by library.sav)
pub fn virtual_library_mount() -> (String, std::path::PathBuf) {
    let mount_dir = std::env::temp_dir().join("sparkmpv_library");
    let _ = std::fs::create_dir_all(&mount_dir);
    ("Library".to_string(), mount_dir)
}

pub fn is_library_mount(path: &Path) -> bool {
    path == std::env::temp_dir().join("sparkmpv_library")
}

pub fn is_in_library(path: &Path) -> bool {
    path.starts_with(std::env::temp_dir().join("sparkmpv_library"))
}

pub fn resolve_real_path(path: &Path) -> std::path::PathBuf {
    if is_in_library(path) {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    }
}

#[cfg(unix)]
pub fn sync_virtual_library() {
    use std::collections::HashSet;
    let (_, mount_dir) = virtual_library_mount();
    let mut expected = HashSet::new();

    for lib_dir in crate::library::load_library() {
        if let Ok(rd) = std::fs::read_dir(&lib_dir) {
            for entry in rd.flatten() {
                let target = entry.path();
                let raw_name = entry.file_name().to_string_lossy().to_string();
                if raw_name.starts_with('.') {
                    continue;
                }
                let mut link_name = raw_name.clone();
                let mut counter = 2;
                while expected.contains(&link_name) {
                    link_name = format!("{} ({})", raw_name, counter);
                    counter += 1;
                }
                expected.insert(link_name.clone());
                let link_path = mount_dir.join(&link_name);

                let needs_update = match std::fs::read_link(&link_path) {
                    Ok(existing_target) => existing_target != target,
                    Err(_) => true,
                };
                if needs_update {
                    let _ = std::fs::remove_file(&link_path);
                    let _ = std::os::unix::fs::symlink(&target, &link_path);
                }
            }
        }
    }

    if let Ok(rd) = std::fs::read_dir(&mount_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !expected.contains(&name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(not(unix))]
pub fn sync_virtual_library() {}


fn find_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}
