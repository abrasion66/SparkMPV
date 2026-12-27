use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat { Zip, TarGz, TarZst, TarXz, Tar, SevenZip, Rar }

impl ArchiveFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let raw_lower = path.file_name()?.to_string_lossy().to_ascii_lowercase();
        let lower = raw_lower.strip_suffix(".fmpart").unwrap_or(&raw_lower);
        if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") { Some(Self::TarGz) }
        else if lower.ends_with(".tar.zst") || lower.ends_with(".tzst") { Some(Self::TarZst) }
        else if lower.ends_with(".tar.xz") || lower.ends_with(".txz") { Some(Self::TarXz) }
        else if lower.ends_with(".tar") { Some(Self::Tar) }
        else if lower.ends_with(".zip") { Some(Self::Zip) }
        else if lower.ends_with(".7z") { Some(Self::SevenZip) }
        else if lower.ends_with(".rar") { Some(Self::Rar) }
        else { None }
    }
    pub fn display_badge(self) -> &'static str {
match self { Self::Zip => "ZIP", Self::TarGz => "TAR.GZ", Self::TarZst => "TAR.ZST", Self::TarXz => "TAR.XZ", Self::Tar => "TAR", Self::SevenZip => "7Z", Self::Rar => "RAR" }
}
pub fn is_read_only_format(self) -> bool { matches!(self, Self::Rar) }
}

pub fn is_supported_archive(path: &Path) -> bool { path.is_file() && ArchiveFormat::from_path(path).is_some() }

#[derive(Debug, Clone)]
pub struct ArchiveEntry { pub path: PathBuf, pub name: String, pub is_directory: bool, pub size: u64 }

fn normalized_internal(path: &str) -> String { path.trim_matches('/').replace('\\', "/") }
fn zip_error(error: zip::result::ZipError) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, error) }
fn safe_relative(path: &Path) -> io::Result<PathBuf> {
let mut out = PathBuf::new();
for c in path.components() {
match c { Component::Normal(p) => out.push(p), Component::CurDir => {}, _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "Chemin invalide")) }
}
if out.as_os_str().is_empty() { return Err(io::Error::new(io::ErrorKind::InvalidData, "Chemin vide")); }
Ok(out)
}

pub fn list_zip(archive_path: &Path, internal_dir: &str) -> io::Result<Vec<ArchiveEntry>> {
let fmt = ArchiveFormat::from_path(archive_path).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Format inconnu"))?;
let raw_items: Vec<(String, bool, u64)> = match fmt {
ArchiveFormat::Zip => {
let mut arc = ZipArchive::new(File::open(archive_path)?).map_err(zip_error)?;
(0..arc.len()).filter_map(|i| arc.by_index(i).ok().map(|it| (it.name().replace('\\', "/"), it.is_dir(), it.size()))).collect()
}
ArchiveFormat::Tar | ArchiveFormat::TarGz | ArchiveFormat::TarZst | ArchiveFormat::TarXz => {
let mut cmd = Command::new("tar");
match fmt { ArchiveFormat::TarGz => { cmd.arg("-ztvf"); } ArchiveFormat::TarZst => { cmd.args(["--zstd", "-tvf"]); } ArchiveFormat::TarXz => { cmd.arg("-Jtvf"); } _ => { cmd.arg("-tvf"); } }
let out = cmd.arg(archive_path).output()?;
if !out.status.success() { return Err(io::Error::new(io::ErrorKind::InvalidData, "Erreur tar")); }
String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| {
let p: Vec<&str> = l.split_whitespace().collect();
if p.len() < 6 { return None; }
let pos = l.find(p[4])?;
let name = l[pos + p[4].len()..].trim().split(" -> ").next()?.trim();
Some((name.replace('\\', "/"), p[0].starts_with('d') || l.ends_with('/'), p[2].parse().unwrap_or(0)))
}).collect()
}
ArchiveFormat::Rar | ArchiveFormat::SevenZip => {
if fmt == ArchiveFormat::Rar {
if let Ok(out) = Command::new("unrar").args(["lb"]).arg(archive_path).output() {
if out.status.success() {
return build_entries(String::from_utf8_lossy(&out.stdout).lines().map(|l| (l.trim().replace('\\', "/"), l.trim().ends_with('/'), 0)).collect(), internal_dir);
}
}
}
let out = Command::new("7z").args(["l", "-ba"]).arg(archive_path).output()?;
if !out.status.success() { return Err(io::Error::new(io::ErrorKind::InvalidData, "Erreur 7z/unrar")); }
String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| {
let cols: Vec<&str> = l.split_whitespace().collect();
if cols.len() < 5 { return None; }
let is_dir = cols[2].starts_with('D');
let size = if is_dir { 0 } else { cols[3].parse().unwrap_or(0) };
let name = cols[cols.len() - 1].replace('\\', "/");
Some((name, is_dir, size))
}).collect()
}
};
build_entries(raw_items, internal_dir)
}

fn build_entries(raw_items: Vec<(String, bool, u64)>, internal_dir: &str) -> io::Result<Vec<ArchiveEntry>> {
let prefix = normalized_internal(internal_dir);
let prefix = if prefix.is_empty() { String::new() } else { format!("{prefix}/") };
let mut entries: Vec<ArchiveEntry> = Vec::new();
for (raw, item_dir, size) in raw_items {
let clean = raw.trim_start_matches("./");
if !clean.starts_with(&prefix) { continue; }
let rem = &clean[prefix.len()..];
if rem.is_empty() { continue; }
let is_dir = item_dir || rem.contains('/');
let child = rem.split('/').next().unwrap_or_default();
if child.is_empty() { continue; }
let cpath = if prefix.is_empty() { child.to_string() } else { format!("{prefix}{child}") };
if let Some(ex) = entries.iter_mut().find(|e| e.path == PathBuf::from(&cpath)) {
if is_dir { ex.is_directory = true; } else { ex.size = size; }
continue;
}
entries.push(ArchiveEntry { path: PathBuf::from(cpath), name: child.to_string(), is_directory: is_dir, size: if is_dir { 0 } else { size } });
}
entries.sort_by(|a, b| b.is_directory.cmp(&a.is_directory).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
Ok(entries)
}

#[derive(Clone)]
struct PlannedExtractEntry { index: usize, raw_name: String, relative_path: PathBuf, is_directory: bool, size: u64 }

fn compute_common_parent(selected_names: &[String], is_root_dir: bool) -> String {
    if is_root_dir && selected_names.len() == 1 && !selected_names[0].contains('/') { return selected_names[0].clone(); }
let mut common: Option<Vec<&str>> = None;
for name in selected_names {
let p: Vec<&str> = name.split('/').filter(|s| !s.is_empty()).collect();
let p = p.get(..p.len().saturating_sub(1)).unwrap_or(&[]).to_vec();
common = Some(match common { None => p, Some(prev) => prev.into_iter().zip(p).take_while(|(a, b)| a == b).map(|(a, _)| a).collect() });
}
common.unwrap_or_default().join("/")
}

fn plan_selected_entries(archive: &mut ZipArchive<File>, selected: &[PathBuf]) -> io::Result<Vec<PlannedExtractEntry>> {
let names: Vec<String> = selected.iter().map(|p| normalized_internal(&p.to_string_lossy())).filter(|s| !s.is_empty()).collect();
if names.is_empty() { return Ok(Vec::new()); }
let is_root = names.len() == 1 && !names[0].contains('/') && (0..archive.len()).any(|i| archive.by_index(i).map(|it| it.is_dir() && it.name().trim_end_matches('/') == names[0]).unwrap_or(false));
let common = compute_common_parent(&names, is_root);
let mut planned = Vec::new();
let mut seen = HashSet::new();
for index in 0..archive.len() {
let item = archive.by_index(index).map_err(zip_error)?;
let norm = item.name().replace('\\', "/").trim_end_matches('/').to_string();
if !names.iter().any(|n| norm == *n || norm.starts_with(&format!("{}/", n.trim_end_matches('/')))) || !seen.insert(norm.clone()) { continue; }
let Some(enc) = item.enclosed_name() else { continue; };
let enc = safe_relative(&enc)?;
let enc_s = enc.to_string_lossy().replace('\\', "/");
let parent_prefix = common.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
let rel = if parent_prefix.is_empty() { enc } else if let Some(r) = enc_s.strip_prefix(&format!("{parent_prefix}/")) { safe_relative(Path::new(r))? } else { enc };
planned.push(PlannedExtractEntry { index, raw_name: norm, relative_path: rel, is_directory: item.is_dir(), size: item.size() });
}
Ok(planned)
}

pub fn count_selected_entries(archive_path: &Path, selected: &[PathBuf]) -> io::Result<(usize, u64)> {
if ArchiveFormat::from_path(archive_path) != Some(ArchiveFormat::Zip) { return Ok((selected.len().max(1), 0)); }
let mut arc = ZipArchive::new(File::open(archive_path)?).map_err(zip_error)?;
let entries = plan_selected_entries(&mut arc, selected)?;
Ok((entries.len(), entries.iter().filter(|e| !e.is_directory).map(|e| e.size).sum()))
}

pub fn extract_selected_with_progress_control<F, R, C>(
archive_path: &Path, selected: &[PathBuf], destination: &Path, completed_entries: &mut Vec<String>,
destination_paths: &mut Vec<PathBuf>, progress: &mut F, resolve_conflict: &mut R, should_stop: C,
) -> io::Result<usize>
where F: FnMut(crate::operations::TransferProgress), R: FnMut(&Path, &Path) -> io::Result<crate::conflicts::ConflictChoice>, C: Fn() -> bool {
let fmt = ArchiveFormat::from_path(archive_path).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Format inconnu"))?;
if fmt != ArchiveFormat::Zip {
let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
let staging = std::env::temp_dir().join(format!("fm-ext-{}-{stamp}", std::process::id()));
fs::create_dir_all(&staging)?;
let res = (|| -> io::Result<usize> {
let st = match fmt {
ArchiveFormat::Tar => Command::new("tar").arg("-xf").arg(archive_path).arg("-C").arg(&staging).status(),
ArchiveFormat::TarGz => Command::new("tar").arg("-zxf").arg(archive_path).arg("-C").arg(&staging).status(),
ArchiveFormat::TarZst => Command::new("tar").args(["--zstd", "-xf"]).arg(archive_path).arg("-C").arg(&staging).status(),
ArchiveFormat::TarXz => Command::new("tar").arg("-Jxf").arg(archive_path).arg("-C").arg(&staging).status(),
ArchiveFormat::Rar => Command::new("unrar").args(["x", "-o+", "-y"]).arg(archive_path).arg(&staging).status()
.or_else(|_| Command::new("7z").args(["x", "-y", &format!("-o{}", staging.display())]).arg(archive_path).status()),
ArchiveFormat::SevenZip => Command::new("7z").args(["x", "-y", &format!("-o{}", staging.display())]).arg(archive_path).status(),
ArchiveFormat::Zip => unreachable!(),
}?;
if !st.success() { return Err(io::Error::new(io::ErrorKind::InvalidData, "Échec extraction")); }
let names: Vec<String> = selected.iter().map(|p| normalized_internal(&p.to_string_lossy())).filter(|s| !s.is_empty()).collect();
use crate::conflicts::{available_renamed_path, collect_conflicts, ConflictChoice, ConflictRegistry, RenameStyle};
let items: Vec<PathBuf> = names.iter().map(|n| staging.join(n)).filter(|p| p.exists()).collect();
let mut done = 0;
for src in items {
    let dst = destination.join(src.file_name().unwrap_or_default());
    // 1. Collecter uniquement les vrais conflits via conflicts::collect_conflicts (les dossiers communs sont fusionnés)
    let mut overlaps = Vec::new();
    collect_conflicts(&src, &dst, &mut overlaps)?;
    let mut skip_set = std::collections::HashSet::<PathBuf>::new();
    let mut rename_map = std::collections::HashMap::<PathBuf, PathBuf>::new();

    for (c_src, c_dst) in overlaps {
        match resolve_conflict(&c_src, &c_dst)? {
            ConflictChoice::Overwrite => { let _ = crate::operations::delete_path(&c_dst); }
            ConflictChoice::Skip => { skip_set.insert(c_src); }
            ConflictChoice::Rename => { rename_map.insert(c_src, available_renamed_path(&c_dst, &RenameStyle::Suffix)?); }
            ConflictChoice::Manual(n) => { rename_map.insert(c_src, c_dst.with_file_name(n.trim())); }
            ConflictChoice::Defer => {
                let mut r = ConflictRegistry::load(destination).unwrap_or_default();
                r.add(c_src.clone(), c_dst);
                r.save_atomic(destination)?;
                skip_set.insert(c_src);
            }
            ConflictChoice::Cancel => return Err(io::Error::new(io::ErrorKind::Interrupted, "Annulé")),
        }
    }

    // 2. Copier l arborescence en fusionnant les dossiers existants et en respectant skip_set / rename_map
    fn copy_merged_tree<F, C>(
        s: &Path, d: &Path, skip: &std::collections::HashSet<PathBuf>, renames: &std::collections::HashMap<PathBuf, PathBuf>,
        dest_paths: &mut Vec<PathBuf>, progress: &mut F, should_stop: &C,
    ) -> io::Result<usize>
    where F: FnMut(crate::operations::TransferProgress), C: Fn() -> bool {
        if skip.contains(s) { return Ok(1); }
        let target = renames.get(s).cloned().unwrap_or_else(|| d.to_path_buf());
        let meta = fs::symlink_metadata(s)?;
        if meta.is_dir() && !meta.file_type().is_symlink() {
            fs::create_dir_all(&target)?;
            dest_paths.push(target.clone());
            let mut n = 1;
            for entry in fs::read_dir(s)? {
                let entry = entry?;
                n += copy_merged_tree(&entry.path(), &target.join(entry.file_name()), skip, renames, dest_paths, progress, should_stop)?;
            }
            Ok(n)
        } else {
            let n = crate::copy::copy_path_with_progress_control(s, &target, progress, should_stop)?;
            dest_paths.push(target);
            Ok(n)
        }
    }

    done += copy_merged_tree(&src, &dst, &skip_set, &rename_map, destination_paths, progress, &should_stop)?;
}
Ok(done)
})();
let _ = fs::remove_dir_all(&staging);
return res;
}
use crate::conflicts::{available_renamed_path, ConflictChoice, ConflictRegistry, RenameStyle};
fs::create_dir_all(destination)?;
let mut arc = ZipArchive::new(File::open(archive_path)?).map_err(zip_error)?;
let entries = plan_selected_entries(&mut arc, selected)?;
let total = entries.len();
let mut completed = 0;
let mut buffer = [0u8; 64 * 1024];
for entry in entries {
if should_stop() { return Err(io::Error::new(io::ErrorKind::Interrupted, "Interrompu")); }
let target = destination.join(&entry.relative_path);
if entry.is_directory {
fs::create_dir_all(&target)?; completed_entries.push(entry.raw_name); destination_paths.push(target.clone()); completed += 1;
progress(crate::operations::TransferProgress { completed, total, current_folder: destination.to_path_buf(), folder_completed: completed, folder_total: total, current_item: target, current_bytes: 0, total_bytes: 0 });
continue;
}
if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
let mut actual = target.clone();
if fs::symlink_metadata(&actual).is_ok() {
match resolve_conflict(&PathBuf::from(&entry.raw_name), &actual)? {
ConflictChoice::Overwrite => { let _ = fs::remove_file(&actual); }
ConflictChoice::Skip => { completed += 1; continue; }
ConflictChoice::Rename => actual = available_renamed_path(&actual, &RenameStyle::Suffix)?,
ConflictChoice::Manual(n) => actual = actual.with_file_name(n.trim()),
ConflictChoice::Defer => { let mut r = ConflictRegistry::load(destination).unwrap_or_default(); r.add(PathBuf::from(&entry.raw_name), actual); r.save_atomic(destination)?; completed += 1; continue; }
ConflictChoice::Cancel => return Err(io::Error::new(io::ErrorKind::Interrupted, "Annulé")),
}
}
let mut item = arc.by_index(entry.index).map_err(zip_error)?;
let mut out = OpenOptions::new().write(true).create_new(true).open(&actual)?;
let mut cur = 0u64;
loop {
if should_stop() { drop(out); let _ = fs::remove_file(&actual); return Err(io::Error::new(io::ErrorKind::Interrupted, "Interrompu")); }
let n = item.read(&mut buffer)?; if n == 0 { break; }
out.write_all(&buffer[..n])?; cur += n as u64;
progress(crate::operations::TransferProgress { completed, total, current_folder: destination.to_path_buf(), folder_completed: completed, folder_total: total, current_item: actual.clone(), current_bytes: cur, total_bytes: entry.size });
}
completed_entries.push(entry.raw_name); destination_paths.push(actual); completed += 1;
}
Ok(completed)
}

pub fn extract_selected_for_trash(archive_path: &Path, selected: &[PathBuf], destination: &Path) -> io::Result<Vec<PathBuf>> {
    if ArchiveFormat::from_path(archive_path) != Some(ArchiveFormat::Zip) { return Err(io::Error::new(io::ErrorKind::Unsupported, "Archive non modifiable")); }
    fs::create_dir_all(destination)?;
    let names: Vec<String> = selected.iter().map(|p| normalized_internal(&p.to_string_lossy())).filter(|s| !s.is_empty()).collect();
    let mut arc = ZipArchive::new(File::open(archive_path)?).map_err(zip_error)?;
    for i in 0..arc.len() {
        let mut item = arc.by_index(i).map_err(zip_error)?;
        let norm = item.name().replace('\\', "/").trim_end_matches('/').to_string();
if !names.iter().any(|n| norm == *n || norm.starts_with(&format!("{n}/"))) { continue; }
let Some(enc) = item.enclosed_name() else { continue; };
let target = destination.join(safe_relative(&enc)?);
if item.is_dir() { fs::create_dir_all(&target)?; } else { if let Some(p) = target.parent() { fs::create_dir_all(p)?; } io::copy(&mut item, &mut OpenOptions::new().write(true).create_new(true).open(&target)?)?; }
}
Ok(names.iter().filter_map(|n| safe_relative(Path::new(n)).ok().map(|r| destination.join(r))).filter(|p| p.exists()).collect())
}

pub fn delete_entries(archive_path: &Path, selected: &[PathBuf]) -> io::Result<usize> {
if ArchiveFormat::from_path(archive_path) != Some(ArchiveFormat::Zip) { return Err(io::Error::new(io::ErrorKind::Unsupported, "Format en lecture seule")); }
let names: Vec<String> = selected.iter().map(|p| normalized_internal(&p.to_string_lossy())).filter(|s| !s.is_empty()).collect();
let tmp = archive_path.with_extension("zip.fm-tmp");
let mut arc = ZipArchive::new(File::open(archive_path)?).map_err(zip_error)?;
let mut writer = ZipWriter::new(File::create(&tmp)?);
let mut removed = 0;
for i in 0..arc.len() {
let mut item = arc.by_index(i).map_err(zip_error)?;
let raw = item.name().replace('\\', "/");
let norm = raw.trim_end_matches('/');
if names.iter().any(|n| norm == *n || norm.starts_with(&format!("{n}/"))) { removed += 1; continue; }
let opts = SimpleFileOptions::default().compression_method(item.compression());
if item.is_dir() { writer.add_directory(raw, opts).map_err(zip_error)?; } else { writer.start_file(raw, opts).map_err(zip_error)?; io::copy(&mut item, &mut writer)?; }
}
writer.finish().map_err(zip_error)?;
fs::rename(&tmp, archive_path)?;
Ok(removed)
}

pub fn create_archive_with_parent(sources: &[PathBuf], destination: &Path, include_parent: bool) -> io::Result<()> {
let fmt = ArchiveFormat::from_path(destination).unwrap_or(ArchiveFormat::Zip);
if fmt == ArchiveFormat::Rar { return Err(io::Error::new(io::ErrorKind::Unsupported, "Création RAR non supportée")); }
if fmt == ArchiveFormat::Zip { return create_zip_with_parent(sources, destination, include_parent); }
let parent = sources[0].parent().unwrap_or_else(|| Path::new("."));
let mut items = Vec::new();
for s in sources {
if !include_parent && s.is_dir() { for c in fs::read_dir(s)?.flatten() { if let Ok(r) = c.path().strip_prefix(s) { items.push(r.to_string_lossy().into_owned()); } } }
else if let Some(n) = s.file_name() { items.push(n.to_string_lossy().into_owned()); }
}
let wd = if !include_parent && sources.len() == 1 && sources[0].is_dir() { sources[0].as_path() } else { parent };
let st = match fmt {
ArchiveFormat::Tar => Command::new("tar").arg("-cf").arg(destination).arg("-C").arg(wd).args(&items).status(),
ArchiveFormat::TarGz => Command::new("tar").arg("-zcf").arg(destination).arg("-C").arg(wd).args(&items).status(),
ArchiveFormat::TarZst => Command::new("tar").args(["--zstd", "-cf"]).arg(destination).arg("-C").arg(wd).args(&items).status(),
ArchiveFormat::TarXz => Command::new("tar").arg("-Jcf").arg(destination).arg("-C").arg(wd).args(&items).status(),
ArchiveFormat::SevenZip => Command::new("7z").arg("a").arg(destination).current_dir(wd).args(&items).status(),
_ => unreachable!(),
}?;
if !st.success() { let _ = fs::remove_file(destination); return Err(io::Error::new(io::ErrorKind::Other, "Échec création archive")); }
Ok(())
}

pub fn create_zip_with_parent(sources: &[PathBuf], destination: &Path, include_parent: bool) -> io::Result<()> {
let mut writer = ZipWriter::new(File::create(destination)?);
let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
for s in sources {
if !include_parent && s.is_dir() { for c in fs::read_dir(s)?.flatten() { add_to_zip(&mut writer, &c.path(), Path::new(&c.file_name()), opts)?; } }
else { add_to_zip(&mut writer, s, Path::new(s.file_name().unwrap_or_default()), opts)?; }
}
writer.finish().map_err(zip_error)?;
Ok(())
}

fn add_to_zip(w: &mut ZipWriter<File>, src: &Path, arc_name: &Path, opts: SimpleFileOptions) -> io::Result<()> {
let name = arc_name.to_string_lossy().replace('\\', "/");
if src.is_dir() {
w.add_directory(format!("{}/", name.trim_end_matches('/')), opts).map_err(zip_error)?;
for c in fs::read_dir(src)?.flatten() { add_to_zip(w, &c.path(), &arc_name.join(c.file_name()), opts)?; }
} else if src.is_file() {
w.start_file(name, opts).map_err(zip_error)?; io::copy(&mut File::open(src)?, w)?;
}
Ok(())
}

#[derive(Debug, Clone)]
pub struct CompressionStats {
    pub progress: f32,
    pub files_done: usize,
    pub files_total: usize,
    pub original_bytes: u64, pub total_bytes: u64,
    pub compressed_bytes: u64,
    pub current_item: String,
}

pub fn total_source_stats(sources: &[PathBuf]) -> (usize, u64) {
    fn walk_dir(dir: &Path) -> (usize, u64) {
        let Ok(rd) = fs::read_dir(dir) else { return (0, 0); };
        let mut acc = (0usize, 0u64);
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue; };
            if ft.is_file() { if let Ok(m) = e.metadata() { acc.0 += 1; acc.1 += m.len(); } }
            else if ft.is_dir() { let sub = walk_dir(&e.path()); acc.0 += sub.0; acc.1 += sub.1; }
        }
        acc
    }
    sources.iter().fold((0, 0), |(c, b), s| {
        if let Ok(m) = fs::symlink_metadata(s) {
            if m.is_file() { (c + 1, b + m.len()) } else if m.is_dir() { let sub = walk_dir(s); (c + sub.0, b + sub.1) } else { (c, b) }
        } else { (c, b) }
    })
}
pub fn total_source_bytes(sources: &[PathBuf]) -> u64 {
    fn walk(p: &Path) -> u64 {
        let Ok(meta) = fs::symlink_metadata(p) else { return 0; };
        if meta.is_file() { return meta.len(); }
        if meta.is_dir() {
            return fs::read_dir(p).map(|rd| rd.flatten().map(|e| walk(&e.path())).sum()).unwrap_or(0);
        }
        0
    }
    sources.iter().map(|s| walk(s)).sum()
}

struct ProgressReader<'a, R: Read, F: FnMut(u64), P: Fn() -> bool, C: Fn() -> bool> { inner: R, on_bytes: &'a mut F, is_paused: &'a P, is_cancelled: &'a C }
impl<'a, R: Read, F: FnMut(u64), P: Fn() -> bool, C: Fn() -> bool> Read for ProgressReader<'a, R, F, P, C> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if (self.is_cancelled)() { return Err(io::Error::new(io::ErrorKind::Interrupted, "Annulé")); }
        while (self.is_paused)() { if (self.is_cancelled)() { return Err(io::Error::new(io::ErrorKind::Interrupted, "Annulé")); } std::thread::sleep(std::time::Duration::from_millis(40)); }
        let max_c = buf.len().min(64 * 1024); let n = self.inner.read(&mut buf[..max_c])?; if n > 0 { (self.on_bytes)(n as u64); } Ok(n)
    }
}
fn append_tar_tree<W: Write, F: FnMut(u64, &str), P: Fn() -> bool, C: Fn() -> bool>(b: &mut tar::Builder<W>, src: &Path, arc: &Path, cb: &mut F, pause: &P, cancel: &C) -> io::Result<()> {
    if (cancel)() { return Err(io::Error::new(io::ErrorKind::Interrupted, "Annulé")); }
    let clean = arc.to_string_lossy().replace('\\', "/").trim_matches('/').to_string();
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() { if !clean.is_empty() { b.append_dir(&clean, src)?; } for c in fs::read_dir(src)?.flatten() { append_tar_tree(b, &c.path(), &arc.join(c.file_name()), cb, pause, cancel)?; } }
    else if meta.is_file() && !clean.is_empty() { let mut h = tar::Header::new_gnu(); h.set_metadata(&meta); h.set_cksum(); let mut f_cb = |n: u64| cb(n, &clean); let mut r = ProgressReader { inner: File::open(src)?, on_bytes: &mut f_cb, is_paused: pause, is_cancelled: cancel }; b.append_data(&mut h, &clean, &mut r)?; }
    Ok(())
}
pub fn create_archive_with_progress<F: FnMut(CompressionStats)>(sources: &[PathBuf], destination: &Path, include_parent: bool, level: i32, on_progress: F) -> io::Result<()> {
    create_archive_with_progress_control(sources, destination, include_parent, level, on_progress, || false, || false)
}
pub fn create_archive_with_progress_control<F: FnMut(CompressionStats), P: Fn() -> bool, C: Fn() -> bool>(sources: &[PathBuf], destination: &Path, include_parent: bool, level: i32, mut on_progress: F, is_paused: P, is_cancelled: C) -> io::Result<()> {
    if sources.is_empty() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "Aucun élément sélectionné.")); }
    if destination.exists() { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Le fichier archive existe déjà.")); }
    let fmt = ArchiveFormat::from_path(destination).unwrap_or(ArchiveFormat::Zip);
    if fmt == ArchiveFormat::Rar { return Err(io::Error::new(io::ErrorKind::Unsupported, "Création RAR non supportée.")); }
    on_progress(CompressionStats { progress: 0.0, files_done: 0, files_total: 1, original_bytes: 0, total_bytes: 0, compressed_bytes: 0, current_item: "Analyse du volume à traiter…".into() });
    let (rf, rb) = total_source_stats(sources); let total_files = rf.max(1); let total_bytes = rb.max(1);
    on_progress(CompressionStats { progress: 0.0, files_done: 0, files_total: total_files, original_bytes: 0, total_bytes, compressed_bytes: 0, current_item: "Démarrage…".into() });
    let (mut processed, mut last_st, mut cached_comp) = (0u64, std::time::Instant::now(), 0u64); let d_clone = destination.to_path_buf();
    let mut rep = |delta: u64, item: &str| {
        processed = (processed + delta).min(total_bytes);
        if last_st.elapsed() >= std::time::Duration::from_millis(200) { cached_comp = fs::metadata(&d_clone).map(|m| m.len()).unwrap_or(cached_comp); last_st = std::time::Instant::now(); }
        let prog = (processed as f32 / total_bytes as f32).clamp(0.0, 0.995);
        on_progress(CompressionStats { progress: prog, files_done: ((total_files as f32 * prog).round() as usize).min(total_files), files_total: total_files, original_bytes: processed, total_bytes, compressed_bytes: cached_comp, current_item: item.to_string() });
    };
    let res: io::Result<()> = match fmt {
        ArchiveFormat::Tar => { let mut b = tar::Builder::new(File::create(destination)?); for s in sources { if !include_parent && s.is_dir() { for c in fs::read_dir(s)?.flatten() { append_tar_tree(&mut b, &c.path(), Path::new(&c.file_name()), &mut rep, &is_paused, &is_cancelled)?; } } else { append_tar_tree(&mut b, s, Path::new(s.file_name().unwrap_or_default()), &mut rep, &is_paused, &is_cancelled)?; } } b.finish()?; Ok(()) }
        ArchiveFormat::TarGz => { let lv = match level { 0 => flate2::Compression::fast(), 2 => flate2::Compression::best(), _ => flate2::Compression::default() }; let mut b = tar::Builder::new(flate2::write::GzEncoder::new(File::create(destination)?, lv)); for s in sources { if !include_parent && s.is_dir() { for c in fs::read_dir(s)?.flatten() { append_tar_tree(&mut b, &c.path(), Path::new(&c.file_name()), &mut rep, &is_paused, &is_cancelled)?; } } else { append_tar_tree(&mut b, s, Path::new(s.file_name().unwrap_or_default()), &mut rep, &is_paused, &is_cancelled)?; } } b.into_inner()?.finish()?; Ok(()) }
        ArchiveFormat::TarZst => { let lv = match level { 0 => 1, 2 => 15, _ => 3 }; let mut enc = zstd::stream::write::Encoder::new(File::create(destination)?, lv)?; let _ = enc.multithread(std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4)); let mut b = tar::Builder::new(enc); for s in sources { if !include_parent && s.is_dir() { for c in fs::read_dir(s)?.flatten() { append_tar_tree(&mut b, &c.path(), Path::new(&c.file_name()), &mut rep, &is_paused, &is_cancelled)?; } } else { append_tar_tree(&mut b, s, Path::new(s.file_name().unwrap_or_default()), &mut rep, &is_paused, &is_cancelled)?; } } b.into_inner()?.finish()?; Ok(()) }
        ArchiveFormat::SevenZip | ArchiveFormat::TarXz => {
            use std::process::Stdio;
            let parent = sources[0].parent().unwrap_or_else(|| Path::new("."));
            let mut items = Vec::new();
            for s in sources {
                if !include_parent && s.is_dir() { for c in fs::read_dir(s)?.flatten() { if let Ok(r) = c.path().strip_prefix(s) { items.push(r.to_string_lossy().into_owned()); } } }
                else if let Some(n) = s.file_name() { items.push(n.to_string_lossy().into_owned()); }
            }
            let wd = if !include_parent && sources.len() == 1 && sources[0].is_dir() { sources[0].as_path() } else { parent };
            if fmt == ArchiveFormat::SevenZip {
                let mx = match level { 0 => "-mx=1", 2 => "-mx=7", _ => "-mx=3" };
                let abs_dest = destination.parent().and_then(|d| fs::canonicalize(d).ok()).map(|d| d.join(destination.file_name().unwrap_or_default())).unwrap_or_else(|| destination.to_path_buf());
                on_progress(CompressionStats { progress: 0.01, files_done: 0, files_total: total_files, original_bytes: 0, total_bytes, compressed_bytes: 0, current_item: "Scan 7-Zip (12 threads)…".into() });
                let mut child = Command::new("7z").args(["a", "-t7z", "-mmt=on", "-md=16m", "-bsp1", "-bse1", "-bb1", "-y", mx]).arg(&abs_dest).current_dir(wd).args(&items).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
                let mut out = child.stdout.take().ok_or_else(|| io::Error::other("Pipe 7z"))?;
                let (tx, rx) = std::sync::mpsc::channel::<f32>();
                std::thread::spawn(move || {
                    let mut b = [0u8; 128]; let mut acc = String::new();
                    while let Ok(n) = out.read(&mut b) {
                        if n == 0 { break; }
                        acc.push_str(&String::from_utf8_lossy(&b[..n]));
                        while let Some(pos) = acc.find([13 as char, 10 as char]) {
                            let line = acc[..pos].trim().to_string(); acc.drain(..=pos);
                            if let Some(pp) = line.find('%') {
                                let ns: String = line[..pp].chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect();
                                if let Ok(v) = ns.parse::<f32>() { let _ = tx.send((v / 100.0).clamp(0.0, 0.995)); }
                            }
                        }
                    }
                });
                let mut cur_p = 0.0f32;
                loop {
                    if is_cancelled() { let _ = child.kill(); let _ = child.wait(); return Err(io::Error::new(io::ErrorKind::Interrupted, "Annulé")); }
                    if is_paused() { std::thread::sleep(std::time::Duration::from_millis(50)); continue; }
                    while let Ok(np) = rx.try_recv() { cur_p = np; }
                    if let Some(st) = child.try_wait()? { if !st.success() { return Err(io::Error::other("Échec 7z")); } break; }
                    let comp_now = fs::metadata(&abs_dest).map(|m| m.len()).unwrap_or(0);
                    let est_done = ((total_bytes as f32) * cur_p) as u64;
                    on_progress(CompressionStats { progress: cur_p, files_done: ((total_files as f32 * cur_p).round() as usize).min(total_files), files_total: total_files, original_bytes: est_done, total_bytes, compressed_bytes: comp_now, current_item: if cur_p <= 0.001 { "Construction du dictionnaire LZMA2…".into() } else { "Compression 7z multi-cœurs…".into() } });
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
            } else {
                let lvl = match level { 0 => "-1", 2 => "-9", _ => "-6" };
                let mut child = Command::new("tar").env("XZ_OPT", format!("-T0 {lvl}")).arg("-Jcf").arg(destination).arg("-C").arg(wd).args(&items).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
                loop {
                    if is_cancelled() { let _ = child.kill(); let _ = child.wait(); return Err(io::Error::new(io::ErrorKind::Interrupted, "Annulé")); }
                    if is_paused() { std::thread::sleep(std::time::Duration::from_millis(50)); continue; }
                    if let Some(st) = child.try_wait()? { if !st.success() { return Err(io::Error::other("Échec tar.xz")); } break; }
                    rep(0, "Compression XZ multi-cœurs…");
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
            Ok(())
        }
        _ => { let cl = match level { 0 => 1, 2 => 9, _ => 6 }; let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(cl)); let mut w = ZipWriter::new(File::create(destination)?); let (mut pf, mut pb) = (0usize, 0u64); let mut buf = vec![0u8; 64 * 1024]; for s in sources { if !include_parent && s.is_dir() { for c in fs::read_dir(s)?.flatten() { add_zip_ctrl(&mut w, &c.path(), Path::new(&c.file_name()), opts, &mut buf, &mut pf, total_files, &mut pb, total_bytes, &d_clone, &mut on_progress, &is_paused, &is_cancelled)?; } } else { add_zip_ctrl(&mut w, s, Path::new(s.file_name().unwrap_or_default()), opts, &mut buf, &mut pf, total_files, &mut pb, total_bytes, &d_clone, &mut on_progress, &is_paused, &is_cancelled)?; } } w.finish().map_err(zip_error)?; Ok(()) }
    };
    if res.is_err() { let _ = fs::remove_file(destination); return res; }
    let final_comp = fs::metadata(destination).map(|m| m.len()).unwrap_or(0);
    on_progress(CompressionStats { progress: 1.0, files_done: total_files, files_total: total_files, original_bytes: total_bytes, total_bytes, compressed_bytes: final_comp, current_item: "Terminé".into() });
    Ok(())
}

fn add_zip_ctrl<F, P, C>(
    w: &mut ZipWriter<File>, src: &Path, arc_name: &Path, opts: SimpleFileOptions,
    buf: &mut [u8], files_done: &mut usize, files_total: usize, processed: &mut u64, total: u64,
    dest_file: &Path, on_progress: &mut F, is_paused: &P, is_cancelled: &C,
) -> io::Result<()>
where F: FnMut(CompressionStats), P: Fn() -> bool, C: Fn() -> bool {
    let name = arc_name.to_string_lossy().replace('\\', "/");
if src.is_dir() {
w.add_directory(format!("{}/", name.trim_end_matches('/')), opts).map_err(zip_error)?;
for c in fs::read_dir(src)?.flatten() {
add_zip_ctrl(w, &c.path(), &arc_name.join(c.file_name()), opts, buf, files_done, files_total, processed, total, dest_file, on_progress, is_paused, is_cancelled)?;
}
} else if src.is_file() {
w.start_file(&name, opts).map_err(zip_error)?;
let mut f = File::open(src)?;
loop {
if is_cancelled() { return Err(io::Error::new(io::ErrorKind::Interrupted, "Compression annulée.")); }
while is_paused() {
if is_cancelled() { return Err(io::Error::new(io::ErrorKind::Interrupted, "Compression annulée.")); }
std::thread::sleep(std::time::Duration::from_millis(40));
}
let n = f.read(buf)?;
if n == 0 { break; }
w.write_all(&buf[..n])?;
*processed += n as u64;
if (*processed / (512 * 1024)) % 4 == 0 { let _ = w.flush(); }
let comp_now = fs::metadata(dest_file).map(|m| m.len()).unwrap_or(0);
on_progress(CompressionStats {
progress: (*processed as f32 / total as f32).clamp(0.0, 0.99),
files_done: *files_done, files_total,
original_bytes: *processed, total_bytes: total, compressed_bytes: comp_now, current_item: name.clone(),
});
}
*files_done = (*files_done + 1).min(files_total);
}
Ok(())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ArchiveResumeState {
    pub final_target: PathBuf,
    pub part_file: PathBuf,
    pub sources: Vec<PathBuf>,
    pub include_parent: bool,
    pub level: i32,
}

pub fn fmpart_meta_path(part_file: &Path) -> PathBuf {
    PathBuf::from(format!("{}.json", part_file.display()))
}

pub fn save_resume_meta(state: &ArchiveResumeState) {
    if let Ok(data) = serde_json::to_vec_pretty(state) {
        let _ = fs::write(fmpart_meta_path(&state.part_file), data);
    }
}

pub fn load_resume_meta(part_file: &Path) -> io::Result<ArchiveResumeState> {
    let data = fs::read(fmpart_meta_path(part_file))?;
    serde_json::from_slice(&data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn cleanup_resume_files(part_file: &Path) {
    let _ = fs::remove_file(part_file);
    let _ = fs::remove_file(fmpart_meta_path(part_file));
}

pub fn run_resumable_archive_with_suspend<F, P, C, S>(
    resume_state: &ArchiveResumeState,
    on_progress: F,
    is_paused: P,
    is_cancelled: C,
    is_suspended: S,
) -> io::Result<()>
where
    F: FnMut(CompressionStats),
    P: Fn() -> bool,
    C: Fn() -> bool,
    S: Fn() -> bool,
{
    save_resume_meta(resume_state);
    let _ = fs::remove_file(&resume_state.part_file);
    let res = create_archive_with_progress_control(
        &resume_state.sources,
        &resume_state.part_file,
        resume_state.include_parent,
        resume_state.level,
        on_progress,
        is_paused,
        is_cancelled,
    );
    match res {
        Ok(()) => {
            fs::rename(&resume_state.part_file, &resume_state.final_target)?;
            let _ = fs::remove_file(fmpart_meta_path(&resume_state.part_file));
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::Interrupted => {
            if is_suspended() {
                // Suspension volontaire : on garde le .fmpart et .fmpart.json pour reprise ultérieure
                if !resume_state.part_file.exists() {
                    let _ = File::create(&resume_state.part_file);
                }
                Err(io::Error::new(io::ErrorKind::WouldBlock, "Compression suspendue"))
            } else {
                // Annulation définitive : on supprime tout
                cleanup_resume_files(&resume_state.part_file);
                Err(e)
            }
        }
        Err(e) => Err(e),
    }
}

pub fn run_resumable_archive<F, P, C>(
    resume_state: &ArchiveResumeState,
    on_progress: F,
    is_paused: P,
    is_cancelled: C,
) -> io::Result<()>
where
    F: FnMut(CompressionStats),
    P: Fn() -> bool,
    C: Fn() -> bool,
{
    run_resumable_archive_with_suspend(resume_state, on_progress, is_paused, is_cancelled, || false)
}
