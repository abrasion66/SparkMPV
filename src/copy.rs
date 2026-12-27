//! Point d’entrée unique des copies FileMASTER.
//! Les interfaces (menu, clavier, glisser-déposer) doivent créer un TransferJob
//! et passer par le moteur de transfert de main.rs pour conserver conflits,
//! progression, pause, reprise et annulation. Ces primitives sont utilisées
//! exclusivement par ce moteur.
use std::{io, path::Path};

pub fn copy_path(source: &Path, destination: &Path) -> io::Result<()> {
    crate::operations::copy_path_with_progress(source, destination, &mut |_| {}).map(|_| ())
}

pub fn copy_path_with_progress_control<F, C>(
    source: &Path, destination: &Path, progress: &mut F, should_stop: C,
) -> io::Result<usize>
where
    F: FnMut(crate::operations::TransferProgress),
    C: Fn() -> bool,
{
    crate::operations::copy_path_with_progress_control(source, destination, progress, should_stop)
}
