use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Inspecte les octets d'en-tête (magic bytes) d'un fichier pour déterminer
/// son vrai format multimédia indépendamment de son extension.
pub fn detect_media_format(path: &Path) -> Option<&'static str> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 64];
    let n = file.read(&mut buf).ok()?;
    if n < 4 {
        return None;
    }
    let h = &buf[..n];

    // 1. Matroska / WebM (EBML : 1A 45 DF A3)
    if h.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        if find_subslice(h, b"webm") {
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
    if h[0] == 0x47 && n >= 16 {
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

    // 10. MP3 (Tag ID3v2 ou frame sync MPEG Audio FF FB / FF F3 / FF F2)
    if h.starts_with(b"ID3") || (h[0] == 0xFF && (h[1] == 0xFB || h[1] == 0xF3 || h[1] == 0xF2)) {
        return Some("MP3");
    }
    if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("sav")) {
        return Some("LIB");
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


fn find_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}
