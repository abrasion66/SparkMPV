use crate::file_entry::FileType;

pub fn detect_type(extension: Option<&str>) -> FileType {
    let ext = match extension {
        Some(value) => value.to_ascii_lowercase(),
        None => return FileType::Unknown,
    };

    if ext.starts_with("tar.") || ext.starts_with("pkg.tar.") || ext.ends_with(".zip") {
        return FileType::Archive;
    }
    if ext.starts_with("img.") || ext.starts_with("iso.") || ext.starts_with("adf.") || ext.starts_with("dms.") || ext.starts_with("qcow2.") {
        return FileType::DiskImage;
    }
    if ext.starts_with("sql.") || ext.starts_with("csv.") || ext.starts_with("json.") || ext.starts_with("xml.") || ext.starts_with("log.") {
        return FileType::Text;
    }

    match ext.as_str() {
        "zip" | "ace" | "rar" | "arj" | "7z" | "tar" | "gz" | "tgz" |
        "bz2" | "xz" | "zst" | "tar.gz" | "tar.zst" | "tar.xz" | "tar.bz2" |
        "tar.lz4" | "lha" | "lzh" => FileType::Archive,

        "txt" | "html" | "htm" | "css" | "xml" | "json" | "csv" |
        "md" | "log" | "ini" | "cfg" | "nfo" => FileType::Text,

        "adf" | "adz" | "dms" | "iso" | "img" => FileType::DiskImage,

        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" => FileType::Image,

        "mp3" | "wav" | "flac" | "ogg" | "m4a" => FileType::Audio,
        "mp4" | "mkv" | "avi" | "mov" | "webm" => FileType::Video,
        "exe" | "com" | "bat" | "cmd" | "msi" | "appimage" | "sh" | "run" => FileType::Executable,

        _ => FileType::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_detection_is_case_insensitive() {
        assert_eq!(detect_type(Some("ZIP")), FileType::Archive);
        assert_eq!(detect_type(Some("Html")), FileType::Text);
    }
}
