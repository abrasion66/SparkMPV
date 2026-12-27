#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropAction { Copy, Move, Cancel }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropOrigin { SamePanel, OtherPanel, External }

/// Règle de FileMASTER Next : dans le même panneau = déplacer ;
/// entre panneaux = copier. Les dépôts externes seront définis par plateforme.
pub fn default_action(origin: DropOrigin) -> DropAction {
    match origin {
        DropOrigin::SamePanel => DropAction::Move,
        DropOrigin::OtherPanel => DropAction::Copy,
        DropOrigin::External => DropAction::Copy,
    }
}

/// Le menu du glisser-déposer au clic droit proposera ces trois choix.
pub const DROP_MENU_LABELS: [&str; 3] = ["Copier ici", "Déplacer ici", "Annuler"];

pub(crate) fn connect_drag_drop_events(ui: &crate::MainWindow, state: &std::rc::Rc<std::cell::RefCell<crate::AppState>>) {
    use slint::ComponentHandle;
    use std::path::Path;
    use crate::{drag_source_is_left, selection_counts, drag_badge_image_with_action, start_transfer_to_panel, start_transfer_to};
    { let s = state.clone(); let sc = state.clone(); let w = ui.as_weak(); ui.on_can_drop_left(move |ev| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; let st = s.borrow(); if st.left.archive.is_some() || st.transfer_rx.is_some() { slint::language::DragAction::None } else { if let Some(u) = w.upgrade() { let p = if sl { &st.left } else { &st.right }; let (d, f) = selection_counts(p); let sig = format!("{sl}:{d}:{f}"); if st.last_left_drag_sig != sig { let img = drag_badge_image_with_action(&u, p, "Copie en cours"); drop(st); sc.borrow_mut().last_left_drag_sig = sig; u.set_left_drag_image(img); } } slint::language::DragAction::Copy } }); }
    { let s = state.clone(); let sc = state.clone(); let w = ui.as_weak(); ui.on_can_drop_right(move |ev| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; let st = s.borrow(); if st.right.archive.is_some() || st.transfer_rx.is_some() { slint::language::DragAction::None } else { if let Some(u) = w.upgrade() { let p = if sl { &st.left } else { &st.right }; let (d, f) = selection_counts(p); let sig = format!("{sl}:{d}:{f}"); if st.last_right_drag_sig != sig { let img = drag_badge_image_with_action(&u, p, "Copie en cours"); drop(st); sc.borrow_mut().last_right_drag_sig = sig; u.set_right_drag_image(img); } } slint::language::DragAction::Copy } }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_drop_left(move |ev| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; if let Some(u) = w.upgrade() { start_transfer_to_panel(&u, &s, sl, false, true); } slint::language::DragAction::Copy }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_drop_right(move |ev| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; if let Some(u) = w.upgrade() { start_transfer_to_panel(&u, &s, sl, false, false); } slint::language::DragAction::Copy }); }

    { let s = state.clone(); let sc = state.clone(); let w = ui.as_weak(); ui.on_can_drop_left_entry(move |ev, idx| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; let st = s.borrow(); if st.left.archive.is_some() || st.transfer_rx.is_some() { return slint::language::DragAction::None; } if let Some(u) = w.upgrade() { let p = if sl { &st.left } else { &st.right }; let (d, f) = selection_counts(p); let target_dir = (idx >= 0).then(|| st.left.visible_entries().get(idx as usize).filter(|e| e.is_directory).map(|e| e.name.clone())).flatten(); let lbl = target_dir.as_deref().map(|n| format!("Copier dans {n}")).unwrap_or_else(|| "Copie en cours".to_string()); let sig = format!("{sl}:{d}:{f}:{lbl}"); if st.last_left_drag_sig != sig { let img = drag_badge_image_with_action(&u, p, &lbl); drop(st); sc.borrow_mut().last_left_drag_sig = sig; if sl { u.set_left_drag_image(img); } else { u.set_right_drag_image(img); } } } slint::language::DragAction::Copy }); }
    { let s = state.clone(); let sc = state.clone(); let w = ui.as_weak(); ui.on_can_drop_right_entry(move |ev, idx| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; let st = s.borrow(); if st.right.archive.is_some() || st.transfer_rx.is_some() { return slint::language::DragAction::None; } if let Some(u) = w.upgrade() { let p = if sl { &st.left } else { &st.right }; let (d, f) = selection_counts(p); let target_dir = (idx >= 0).then(|| st.right.visible_entries().get(idx as usize).filter(|e| e.is_directory).map(|e| e.name.clone())).flatten(); let lbl = target_dir.as_deref().map(|n| format!("Copier dans {n}")).unwrap_or_else(|| "Copie en cours".to_string()); let sig = format!("{sl}:{d}:{f}:{lbl}"); if st.last_right_drag_sig != sig { let img = drag_badge_image_with_action(&u, p, &lbl); drop(st); sc.borrow_mut().last_right_drag_sig = sig; if sl { u.set_left_drag_image(img); } else { u.set_right_drag_image(img); } } } slint::language::DragAction::Copy }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_drop_left_entry(move |ev, idx| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; let dst = { let st = s.borrow(); if idx < 0 { st.left.navigation.current_dir.parent().map(Path::to_path_buf) } else { st.left.visible_entries().get(idx as usize).filter(|e| e.is_directory).map(|e| e.path.clone()).or_else(|| Some(st.left.navigation.current_dir.clone())) } }; if let (Some(d), Some(u)) = (dst, w.upgrade()) { start_transfer_to(&u, &s, sl, false, d, true); } slint::language::DragAction::Copy }); }
    { let w = ui.as_weak(); let s = state.clone(); ui.on_drop_right_entry(move |ev, idx| { let Some(sl) = drag_source_is_left(&ev.data) else { return slint::language::DragAction::None; }; let dst = { let st = s.borrow(); if idx < 0 { st.right.navigation.current_dir.parent().map(Path::to_path_buf) } else { st.right.visible_entries().get(idx as usize).filter(|e| e.is_directory).map(|e| e.path.clone()).or_else(|| Some(st.right.navigation.current_dir.clone())) } }; if let (Some(d), Some(u)) = (dst, w.upgrade()) { start_transfer_to(&u, &s, sl, false, d, false); } slint::language::DragAction::Copy }); }
}
