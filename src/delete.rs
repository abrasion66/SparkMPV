use crate::*;

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn collect_matching_trash_items(selected_paths: &[PathBuf]) -> Result<Vec<trash::TrashItem>, String> {
    let all = trash::os_limited::list().map_err(|e| format!("Lecture corbeille impossible : {e}"))?;
    Ok(all.into_iter().filter(|item| {
        let info = PathBuf::from(&item.id);
        let stored = info.parent().and_then(|d| d.parent()).map(|r| r.join("files").join(&item.name));
        let full = item.original_parent.join(&item.name);
        selected_paths.iter().any(|sel| {
            if let Some(sub) = trash_virtual_subpath(sel) {
                let pref = if sub.as_os_str().is_empty() { PathBuf::from("/") } else { Path::new("/").join(&sub) };
                full == pref || full.starts_with(&pref)
            } else { stored.as_ref().is_some_and(|sp| sp == sel) }
        })
    }).collect())
}

pub(crate) fn request_delete(panel: &PanelState, is_left: bool) -> Result<(bool, Vec<PathBuf>), String> {
    if panel.selected_paths.is_empty() { return Err("Sélectionne d abord un élément à supprimer.".into()); }
    Ok((is_left, panel.selected_paths.clone()))
}

fn restore_after_open_archive_deleted(panel: &mut PanelState, archive_marker: Option<FileEntry>) -> bool {
    let Some(archive_path) = panel.archive.as_ref().map(|a| a.file.clone()) else { return false; };
    let Some(marker) = archive_marker else { return false; };
    if archive_path.exists() { return false; }
    let parent = archive_path.parent().map(Path::to_path_buf).unwrap_or_else(|| panel.navigation.current_dir.clone());
    panel.archive = None; panel.navigation.enter(parent.clone()); panel.navigation.current_dir = parent;
    panel.navigation.selected = None; panel.selected_paths.clear(); panel.selection_anchor = None; panel.refresh();
    let ins = panel.entries.iter().position(|e| compare_file_entries(e, &marker, panel.sort_key, panel.sort_ascending).is_gt()).unwrap_or(panel.entries.len());
    if ins > 0 { if let Some(prev) = panel.entries.get(ins - 1).map(|e| e.path.clone()) { panel.navigation.remember_selection(prev.clone()); panel.selected_paths.push(prev.clone()); panel.selection_anchor = Some(prev); } }
    true
}

fn move_panel_out_of_deleted_directory(panel: &mut PanelState, deleted_directories: &[PathBuf]) {
    let browsing = panel.archive.as_ref().map(|a| a.file.clone());
    let current = browsing.as_ref().unwrap_or(&panel.navigation.current_dir).clone();
    let Some(del_anc) = deleted_directories.iter().find(|d| current == **d || current.starts_with(d)) else { return; };
    let mut cand = if browsing.is_some() { del_anc.parent().map(Path::to_path_buf).unwrap_or_else(|| panel.navigation.current_dir.clone()) } else { current.parent().map(Path::to_path_buf).unwrap_or_else(|| current.clone()) };
    while !cand.is_dir() { let Some(p) = cand.parent().map(Path::to_path_buf) else { break; }; if p == cand { break; } cand = p; }
    if cand.is_dir() { panel.archive = None; panel.navigation.enter(cand); panel.selected_paths.clear(); panel.selection_anchor = None; panel.navigation.selected = None; }
}

fn focus_next_after_delete(panel: &mut PanelState, preferred_index: Option<usize>) {
    let visible = panel.visible_entries();
    if visible.is_empty() { panel.selected_paths.clear(); panel.selection_anchor = None; panel.navigation.selected = None; panel.navigation.last_selection.remove(&panel.navigation.current_dir); return; }
    let next_path = visible[preferred_index.unwrap_or(0).min(visible.len() - 1)].path.clone();
    panel.selected_paths = vec![next_path.clone()]; panel.selection_anchor = Some(next_path.clone());
    panel.navigation.selected = Some(next_path.clone()); panel.navigation.remember_selection(next_path);
}

pub(crate) fn confirm_delete(state: &mut AppState) -> Result<String, String> {
    let (is_left, paths, permanent, archive_file) = state.pending_delete.take().ok_or_else(|| "Aucune suppression en attente.".to_string())?;
    let target_idx = { let p = if is_left { &state.left } else { &state.right }; let v = p.visible_entries(); paths.iter().filter_map(|dp| v.iter().position(|e| &e.path == dp)).min() };
    if let Some(archive_path) = archive_file {
        if !permanent {
            let stamp = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
            let staging = archive_path.parent().unwrap_or_else(|| Path::new(".")).join(format!(".fm-trash-{}-{stamp}", std::process::id()));
            let extracted = archive::extract_selected_for_trash(&archive_path, &paths, &staging).map_err(|e| { let _ = operations::delete_path(&staging); format!("{e}") })?;
            for path in &extracted { operations::move_to_trash(path).map_err(|e| { let _ = operations::delete_path(&staging); format!("{e}") })?; }
            let _ = operations::delete_path(&staging);
        }
        let count = archive::delete_entries(&archive_path, &paths).map_err(|e| format!("{e}"))?;
        for panel in [&mut state.left, &mut state.right] {
            if panel.archive.as_ref().is_some_and(|l| l.file == archive_path) { panel.refresh(); focus_next_after_delete(panel, target_idx); }
        }
        return Ok(format!("{count} entrée(s) retirée(s) de l archive ZIP."));
    }
    let del_keys: Vec<PathBuf> = paths.iter().map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone())).collect();
    let la_del = state.left.archive.as_ref().map(|a| fs::canonicalize(&a.file).unwrap_or_else(|_| a.file.clone())).is_some_and(|k| del_keys.iter().any(|p| p == &k)).then(|| state.left.archive.as_ref().and_then(|a| FileEntry::from_path(a.file.clone()).ok())).flatten();
    let ra_del = state.right.archive.as_ref().map(|a| fs::canonicalize(&a.file).unwrap_or_else(|_| a.file.clone())).is_some_and(|k| del_keys.iter().any(|p| p == &k)).then(|| state.right.archive.as_ref().and_then(|a| FileEntry::from_path(a.file.clone()).ok())).flatten();
    let del_dirs: Vec<PathBuf> = paths.iter().filter(|p| p.is_dir()).cloned().collect();
    if paths.iter().any(|p| is_trash_virtual_path(p) || p.to_string_lossy().contains("/Trash/files/")) {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let items = collect_matching_trash_items(&paths)?;
            let n = items.len(); trash::os_limited::purge_all(items).map_err(|e| format!("{e}"))?;
            state.left.refresh(); state.right.refresh();
            focus_next_after_delete(if is_left { &mut state.left } else { &mut state.right }, target_idx);
            return Ok(format!("{n} élément(s) détruit(s) définitivement."));
        }
    }
    let mut deleted = 0usize;
    for path in &paths {
        if permanent { operations::delete_path(path).map_err(|e| format!("{e}"))?; } else { operations::move_to_trash(path).map_err(|e| format!("{e}"))?; }
        deleted += 1;
    }
    let lr = restore_after_open_archive_deleted(&mut state.left, la_del);
    let rr = restore_after_open_archive_deleted(&mut state.right, ra_del);
    if !lr { move_panel_out_of_deleted_directory(&mut state.left, &del_dirs); state.left.refresh(); }
    if !rr { move_panel_out_of_deleted_directory(&mut state.right, &del_dirs); state.right.refresh(); }
    if is_left && !lr { focus_next_after_delete(&mut state.left, target_idx); } else if !is_left && !rr { focus_next_after_delete(&mut state.right, target_idx); }
    Ok(if permanent { format!("{deleted} élément(s) détruit(s) définitivement.") } else { format!("{deleted} élément(s) déplacé(s) dans la corbeille.") })
}
