use crate::*;
use std::collections::VecDeque;
use std::rc::Weak;

thread_local! { static UI_STATE: RefCell<Option<Weak<RefCell<AppState>>>> = const { RefCell::new(None) }; }
pub(crate) fn bind_state(state: &Rc<RefCell<AppState>>) { UI_STATE.with(|c| *c.borrow_mut() = Some(Rc::downgrade(state))); }
pub(crate) fn on_compression_done(ui: &MainWindow, ok: bool) -> bool {
    UI_STATE.with(|c| c.borrow().as_ref().and_then(Weak::upgrade)).map(|sr| {
        let has_batch = { let mut st = sr.borrow_mut(); if let Some(b) = st.archive_batch.as_mut() { if ok { b.created += 1; true } else { st.archive_batch = None; false } } else { false } };
        if has_batch { advance_batch(ui, &sr); }
        has_batch
    }).unwrap_or(false)
}

pub(crate) struct PendingArchiveTask { pub target: PathBuf, pub sources: Vec<PathBuf>, pub include_parent: bool, pub level: i32 }
pub(crate) struct ArchiveBatchState { pub queue: VecDeque<PendingArchiveTask>, pub current_conflict: Option<PendingArchiveTask>, pub apply_to_all: Option<ConflictChoice>, pub created: usize, pub skipped: usize }

pub(crate) fn next_archive_path(target: &Path) -> PathBuf {
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let fnm = target.file_name().and_then(|n| n.to_str()).unwrap_or("Archive.zip");
    let (stem, ext) = [".tar.gz", ".tar.zst", ".tar.xz"].iter().find_map(|e| fnm.strip_suffix(e).map(|s| (s.to_string(), e.to_string())))
        .unwrap_or_else(|| (target.file_stem().and_then(|x| x.to_str()).unwrap_or(fnm).to_string(), target.extension().and_then(|x| x.to_str()).map(|x| format!(".{x}")).unwrap_or_default()));
    (1..10_000).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|c| !c.exists()).unwrap_or_else(|| dir.join(format!("{stem}_new{ext}")))
}

pub(crate) fn advance_batch(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    loop {
        let step = {
            let mut st = state.borrow_mut();
            let Some(b) = st.archive_batch.as_mut() else { return; };
            let Some(mut t) = b.queue.pop_front() else {
                let (c, s) = (b.created, b.skipped);
                st.archive_batch = None; ui.set_zip_dialog_visible(false); ui.set_conflict_dialog_visible(false);
                set_status(ui, &mut st, format!("Compression terminée : {c} créée(s), {s} ignorée(s)."));
                st.left.refresh(); st.right.refresh(); sync_left(ui, &st.left); sync_right(ui, &st.right);
                return;
            };
            if t.target.exists() {
                match b.apply_to_all.clone() {
                    Some(ConflictChoice::Overwrite) => { let _ = operations::delete_path(&t.target); Ok(t) }
                    Some(ConflictChoice::Skip) => { b.skipped += 1; continue; }
                    Some(ConflictChoice::Rename) => { t.target = next_archive_path(&t.target); Ok(t) }
                    Some(ConflictChoice::Cancel | ConflictChoice::Defer) => { st.archive_batch = None; ui.set_zip_dialog_visible(false); set_status(ui, &mut st, "Création annulée."); return; }
                    _ => {
                        let d = t.target.display().to_string();
                        let f = t.target.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
                        let di = fs::metadata(&t.target).map(|m| format_size(m.len()).trim().to_string()).unwrap_or_else(|_| "Existant".into());
                        let si = format!("{} élément(s)", t.sources.len());
                        b.current_conflict = Some(t); Err((d, f, si, di))
                    }
                }
            } else { Ok(t) }
        };
        match step {
            Ok(t) => {
                ui.set_zip_dialog_visible(false);
                let meta = archive::ArchiveResumeState { part_file: PathBuf::from(format!("{}.fmpart", t.target.display())), final_target: t.target, sources: t.sources, include_parent: t.include_parent, level: t.level };
                launch_resumable_compression(ui, state, meta);
                return;
            }
            Err((d, f, si, di)) => {
                ui.set_conflict_hint("L'archive cible existe déjà".into()); ui.set_conflict_source(si.clone().into()); ui.set_conflict_source_info(si.into());
                ui.set_conflict_destination(d.into()); ui.set_conflict_destination_info(di.into()); ui.set_conflict_name(f.into());
                ui.set_conflict_name_invalid(false); ui.set_conflict_dialog_visible(true);
                return;
            }
        }
    }
}

pub(crate) fn handle_conflict(ui: &MainWindow, state: &Rc<RefCell<AppState>>, ch: ConflictChoice, all: bool) -> bool {
    let handled = {
        let mut st = state.borrow_mut();
        let Some(b) = st.archive_batch.as_mut() else { return false; };
        let Some(mut t) = b.current_conflict.take() else { return false; };
        if all { b.apply_to_all = Some(ch.clone()); }
        match ch {
            ConflictChoice::Overwrite => { let _ = operations::delete_path(&t.target); b.queue.push_front(t); }
            ConflictChoice::Skip => { b.skipped += 1; }
            ConflictChoice::Rename => { t.target = next_archive_path(&t.target); b.queue.push_front(t); }
            ConflictChoice::Manual(ref nm) => {
                let c = t.target.parent().unwrap_or_else(|| Path::new(".")).join(nm.trim());
                if nm.trim().is_empty() || c.exists() { ui.set_conflict_name_invalid(true); b.current_conflict = Some(t); return true; }
                t.target = c; b.queue.push_front(t);
            }
            ConflictChoice::Cancel | ConflictChoice::Defer => { st.archive_batch = None; ui.set_conflict_dialog_visible(false); ui.set_zip_dialog_visible(false); set_status(ui, &mut st, "Création annulée."); return true; }
        }
        ui.set_conflict_dialog_visible(false);
        true
    };
    if handled { advance_batch(ui, state); }
    handled
}

struct EtaEstimator { last_tick: Option<Instant>, last_bytes: u64, speed_bps: f64, last_text: Option<Instant>, cached: String }
impl EtaEstimator {
    fn new() -> Self { Self { last_tick: None, last_bytes: 0, speed_bps: 0.0, last_text: None, cached: "Temps restant : calcul...".into() } }
    fn update_bytes(&mut self, done: u64, total: u64) -> String {
        if done >= total && total > 0 { return "Terminé".into(); }
        let now = Instant::now();
        if let Some(pt) = self.last_tick {
            let dt = now.duration_since(pt).as_secs_f64();
            if dt >= 0.25 && done > self.last_bytes {
                let inst = (done - self.last_bytes) as f64 / dt;
                self.speed_bps = if self.speed_bps <= 1.0 { inst } else { 0.25 * inst + 0.75 * self.speed_bps };
                self.last_tick = Some(now); self.last_bytes = done;
            }
        } else if done > 0 { self.last_tick = Some(now); self.last_bytes = done; }
        if self.speed_bps > 1.0 && total > done && self.last_text.map(|t| now.duration_since(t) >= Duration::from_millis(600)).unwrap_or(true) {
            let rem = ((total - done) as f64 / self.speed_bps).round().max(1.0) as u64;
            let dur = if rem < 60 { format!("{} s", rem) } else if rem < 3600 { format!("{} min {:02} s", rem / 60, rem % 60) } else { format!("{} h {:02} min {:02} s", rem / 3600, (rem % 3600) / 60, rem % 60) };
            self.cached = format!("Temps restant : ~ {}  ({:.1} Mo/s)", dur, self.speed_bps / 1_048_576.0);
            self.last_text = Some(now);
        }
        self.cached.clone()
    }
    fn update(&mut self, ratio: f32) -> String { self.update_bytes((ratio.clamp(0.0, 1.0) * 1_000_000.0) as u64, 1_000_000) }
}

pub(crate) fn launch_resumable_compression(ui: &MainWindow, state: &Rc<RefCell<AppState>>, resume_job: archive::ArchiveResumeState) {
    let (arc_pause, arc_cancel, arc_suspend) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    { let mut s = state.borrow_mut(); s.archive_pause = Some(arc_pause.clone()); s.archive_cancel = Some(arc_cancel.clone()); s.archive_suspend = Some(arc_suspend.clone()); }
    ui.set_archive_paused(false); ui.set_archive_compressing(true); ui.set_archive_eta_text("Temps restant : calcul...".into());
    ui.set_archive_progress(0.0); ui.set_archive_ratio(0.01); ui.set_archive_orig_size_text("0 o".into()); ui.set_archive_comp_size_text("0 o".into()); ui.set_archive_progress_text("Reprise / compression en cours...".into());
    archive_batch::bind_state(state); let ui_weak = ui.as_weak();
    thread::spawn(move || {
        let (mut eta, mut last_ui_tick) = (EtaEstimator::new(), Instant::now() - Duration::from_secs(2));
        let res = archive::run_resumable_archive_with_suspend(&resume_job, |st| {
            if last_ui_tick.elapsed() >= Duration::from_millis(200) || st.progress >= 1.0 {
                last_ui_tick = Instant::now();
                let ratio = if st.original_bytes > 0 { (st.compressed_bytes as f32 / st.original_bytes as f32).clamp(0.01, 1.0) } else { 1.0 };
                let prog_txt = Path::new(&st.current_item).file_name().and_then(|n| n.to_str()).unwrap_or(&st.current_item).to_string();
                let orig_txt = if st.total_bytes > 0 { format!("{} / {}", format_size(st.original_bytes).trim(), format_size(st.total_bytes).trim()) } else { format_size(st.original_bytes).trim().to_string() };
                let comp_txt = format_size(st.compressed_bytes).trim().to_string();
                let eta_str = eta.update_bytes(st.original_bytes, st.total_bytes);
                let _ = slint::invoke_from_event_loop({ let w = ui_weak.clone(); move || { if let Some(u) = w.upgrade() { u.set_archive_progress(st.progress); u.set_archive_ratio(ratio); u.set_archive_progress_text(prog_txt.into()); u.set_archive_eta_text(eta_str.into()); u.set_archive_orig_size_text(orig_txt.into()); u.set_archive_comp_size_text(comp_txt.into()); } } });
            }
        }, || arc_pause.load(Ordering::Relaxed), || arc_cancel.load(Ordering::Relaxed), move || arc_suspend.load(Ordering::Relaxed));
        let final_disp = resume_job.final_target.display().to_string();
        let _ = slint::invoke_from_event_loop(move || { if let Some(u) = ui_weak.upgrade() { u.set_archive_compressing(false); u.set_archive_paused(false); if archive_batch::on_compression_done(&u, res.is_ok()) { return; } u.set_zip_dialog_visible(false); match res { Ok(()) => u.set_status(format!("Archive terminée : {final_disp}").into()), Err(e) => u.set_status(format!("Compression interrompue ({e})").into()) } } });
    });
}


fn archive_stem_for_item(p: &Path) -> &str { p.file_stem().and_then(|v| v.to_str()).unwrap_or("Archive") }
fn suggested_zip_name(paths: &[PathBuf], dir: &Path) -> String { let b = if paths.len() == 1 { archive_stem_for_item(&paths[0]) } else { dir.file_name().and_then(|v| v.to_str()).filter(|v| !v.is_empty()).unwrap_or("Archive") }; format!("{b}.zip") }

pub(crate) fn connect_archive_events(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    { let w = ui.as_weak(); let s = state.clone(); ui.on_extract_archive_here(move |is_l, idx| { if let Some(u) = w.upgrade() { let (arc, dst) = { let st = s.borrow(); let p = if is_l { &st.left } else { &st.right }; (p.visible_entries().get(idx as usize).map(|e| e.path.clone()), p.navigation.current_dir.clone()) }; if let Some(a) = arc { let stem = a.file_stem().and_then(|v| v.to_str()).unwrap_or("archive"); let out = dst.join(stem); let _ = fs::create_dir_all(&out); let (mut d, mut dp) = (Vec::new(), Vec::new()); let _ = archive::extract_selected_with_progress_control(&a, &[PathBuf::from("")], &out, &mut d, &mut dp, &mut |_| {}, &mut |_, _| Ok(ConflictChoice::Overwrite), || false); let mut st = s.borrow_mut(); st.left.refresh(); st.right.refresh(); sync_left(&u, &st.left); sync_right(&u, &st.right); } } }); }
    { let w = ui.as_weak(); ui.on_browse_archive_dest(move || { if let Some(u) = w.upgrade() { let cur = u.get_zip_dialog_dest().to_string(); let uw = w.clone(); thread::spawn(move || { let is_kde = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("KDE"); let try_cmd = |bin: &str, args: &[&str]| std::process::Command::new(bin).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|d| !d.is_empty() && Path::new(d).is_dir()); let pick = if is_kde { try_cmd("kdialog", &["--title", "Dossier de destination", "--getexistingdirectory", &cur]).or_else(|| try_cmd("zenity", &["--file-selection", "--directory", "--title=Dossier de destination", &format!("--filename={}", cur.trim_end_matches("/"))])) } else { try_cmd("zenity", &["--file-selection", "--directory", "--title=Dossier de destination", &format!("--filename={}", cur.trim_end_matches("/"))]).or_else(|| try_cmd("kdialog", &["--title", "Dossier de destination", "--getexistingdirectory", &cur])) }.or_else(|| try_cmd("yad", &["--file", "--directory", "--title=Dossier de destination", &format!("--filename={}", cur.trim_end_matches("/"))])); if let Some(dir) = pick { let _ = slint::invoke_from_event_loop(move || { if let Some(u) = uw.upgrade() { u.set_zip_dialog_dest(dir.clone().into()); u.invoke_check_archive_exists(u.get_zip_dialog_name(), u.get_zip_dialog_ext(), dir.into(), u.get_zip_include_parent(), u.get_zip_separate_archives()); } }); } }); } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_create_zip_left(move || { if let Some(u) = w.upgrade() { let st = s.borrow(); let p = if st.left.selected_paths.is_empty() { st.left.navigation.selected.clone().into_iter().collect() } else { st.left.selected_paths.clone() }; let sug = suggested_zip_name(&p, &st.left.navigation.current_dir); u.set_zip_dialog_left(true); u.set_zip_dialog_name(sug.strip_suffix(".zip").unwrap_or(&sug).into()); u.set_zip_dialog_ext(".zip".into()); u.set_zip_dialog_dest(st.left.navigation.current_dir.display().to_string().into()); u.set_zip_compression_level(1); u.set_zip_include_parent(true); u.set_zip_separate_archives(false); u.set_zip_has_directory(p.iter().any(|x| x.is_dir())); u.set_zip_date_prefix(String::new().into()); u.set_zip_date_suffix(String::new().into()); u.set_zip_dialog_visible(true); } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_create_zip_right(move || { if let Some(u) = w.upgrade() { let st = s.borrow(); let p = if st.right.selected_paths.is_empty() { st.right.navigation.selected.clone().into_iter().collect() } else { st.right.selected_paths.clone() }; let sug = suggested_zip_name(&p, &st.right.navigation.current_dir); u.set_zip_dialog_left(false); u.set_zip_dialog_name(sug.strip_suffix(".zip").unwrap_or(&sug).into()); u.set_zip_dialog_ext(".zip".into()); u.set_zip_dialog_dest(st.right.navigation.current_dir.display().to_string().into()); u.set_zip_compression_level(1); u.set_zip_include_parent(true); u.set_zip_separate_archives(false); u.set_zip_has_directory(p.iter().any(|x| x.is_dir())); u.set_zip_date_prefix(String::new().into()); u.set_zip_date_suffix(String::new().into()); u.set_zip_dialog_visible(true); } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_check_archive_exists(move |n, ext, dest, _, sep| { if let Some(u) = w.upgrade() { let d = Path::new(dest.trim()); if sep { let st = s.borrow(); let p = if u.get_zip_dialog_left() { &st.left } else { &st.right }; let paths = if p.selected_paths.is_empty() { p.navigation.selected.clone().into_iter().collect::<Vec<_>>() } else { p.selected_paths.clone() }; let hits: Vec<String> = paths.iter().filter_map(|it| { let fnm = format!("{}{ext}", archive_stem_for_item(it)); d.join(&fnm).exists().then_some(fnm) }).collect(); u.set_zip_name_exists(!hits.is_empty()); u.set_zip_conflict_message(if hits.is_empty() { "".into() } else { format!("{} archive(s) existante(s) : {}", hits.len(), hits.join(", ")).into() }); } else { let ex = !n.trim().is_empty() && d.join(format!("{}{ext}", n.trim())).exists(); u.set_zip_name_exists(ex); u.set_zip_conflict_message(if ex { format!("Archive existante : {}{ext}", n.trim()).into() } else { "".into() }); } } }); }

    { let w = ui.as_weak(); let s = state.clone(); ui.on_pause_archive(move || { if let Some(p) = s.borrow().archive_pause.as_ref() { p.store(true, Ordering::Relaxed); } if let Some(u) = w.upgrade() { u.set_archive_paused(true); } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_resume_archive(move || { if let Some(p) = s.borrow().archive_pause.as_ref() { p.store(false, Ordering::Relaxed); } if let Some(u) = w.upgrade() { u.set_archive_paused(false); } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_suspend_archive(move || { let st = s.borrow(); if let Some(x) = st.archive_suspend.as_ref() { x.store(true, Ordering::Relaxed); } if let Some(c) = st.archive_cancel.as_ref() { c.store(true, Ordering::Relaxed); } if let Some(u) = w.upgrade() { u.set_archive_paused(false); } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_cancel_archive(move || { let st = s.borrow(); if let Some(x) = st.archive_suspend.as_ref() { x.store(false, Ordering::Relaxed); } if let Some(c) = st.archive_cancel.as_ref() { c.store(true, Ordering::Relaxed); } if let Some(u) = w.upgrade() { u.set_archive_paused(false); } }); }
    { let w = ui.as_weak(); ui.on_append_archive_date(move || { if let Some(u) = w.upgrade() { let stamp = chrono::Local::now().format("%y%m%d%H%M").to_string(); let (cur_p, cur_s) = (u.get_zip_date_prefix().to_string(), u.get_zip_date_suffix().to_string()); let (next_p, next_s) = if cur_p.is_empty() && cur_s.is_empty() { (format!("{stamp}_"), String::new()) } else if !cur_p.is_empty() { (String::new(), format!("_{stamp}")) } else { (String::new(), String::new()) }; u.set_zip_date_prefix(next_p.clone().into()); u.set_zip_date_suffix(next_s.clone().into()); let full_stem = format!("{next_p}{}{next_s}", u.get_zip_dialog_name()); u.invoke_check_archive_exists(full_stem.into(), u.get_zip_dialog_ext(), u.get_zip_dialog_dest(), u.get_zip_include_parent(), u.get_zip_separate_archives()); } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_create_archive_start(move |name, dest, is_l, inc_p, sep, lvl, ovw| {
        let Some(u) = w.upgrade() else { return };
        let (paths, def_d) = { let st = s.borrow(); let p = if is_l { &st.left } else { &st.right }; (if p.selected_paths.is_empty() { p.navigation.selected.clone().into_iter().collect::<Vec<_>>() } else { p.selected_paths.clone() }, p.navigation.current_dir.clone()) };
        if paths.is_empty() || name.trim().is_empty() { return; }
        let dir = if dest.trim().is_empty() { def_d } else { PathBuf::from(dest.trim()) };
        let mut queue = std::collections::VecDeque::new();
        if sep { let ext = u.get_zip_dialog_ext().to_string(); for item in paths { queue.push_back(archive_batch::PendingArchiveTask { target: dir.join(format!("{}{ext}", archive_stem_for_item(&item))), sources: vec![item], include_parent: inc_p, level: lvl }); } }
        else { queue.push_back(archive_batch::PendingArchiveTask { target: dir.join(name.trim()), sources: paths, include_parent: inc_p, level: lvl }); }
        s.borrow_mut().archive_batch = Some(archive_batch::ArchiveBatchState { queue, current_conflict: None, apply_to_all: ovw.then_some(ConflictChoice::Overwrite), created: 0, skipped: 0 });
        archive_batch::advance_batch(&u, &s);
    }); }
}
