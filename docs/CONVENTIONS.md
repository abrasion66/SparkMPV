# Conventions d'architecture et de développement — FileMASTER Next

## 1. Convention de nommage (`<famille>_<fonction>`)
Dans `src/ui/`, chaque fichier est préfixé par sa famille fonctionnelle afin de regrouper naturellement les modules dans l'arborescence, et son composant exporté reprend exactement ce nom en PascalCase :

- **Boîtes de dialogue (`dialog_*.slint` → `Dialog*`)** — 1 dialogue = 1 fichier :
  - `dialog_archive.slint` (`DialogArchive`)
  - `dialog_conflict.slint` (`DialogConflict`)
  - `dialog_delete.slint` (`DialogDelete`)
  - `dialog_exit.slint` (`DialogExit`)
  - `dialog_help.slint` (`DialogHelp`)
  - `dialog_open_with.slint` (`DialogOpenWith`)
  - `dialog_prompt.slint` (`DialogPrompt`)
  - `dialog_settings.slint` (`DialogSettings`)
  - `dialog_splash.slint` (`DialogSplash`)
  - `dialog_transfer.slint` (`DialogTransfer`)
  - `dialog_undo.slint` (`DialogUndo`)
- **Panneaux (`panel_*.slint` → `Panel*`)** : `panel_file.slint` (`PanelFile`, instancié pour gauche et droite)
- **Barres d'outils (`toolbar_*.slint` → `Toolbar*`)** : `toolbar_center.slint` (`ToolbarCenter`)
- **Menus flottants (`menu_*.slint` → `Menu*`)** : `menu_popups.slint` (`MenuPopups`)
- **Raccourcis clavier (`shortcut_*.slint` → `Shortcut*`)** : `shortcut_keyboard.slint` (`ShortcutKeyboard`)
- **Socle visuel** : `theme.slint` (`Theme`), `widgets.slint` (`ToolButton`, `PathBar`, `DiskUsageBar`, `ContextMenuItem`, etc.)

## 2. Séparation UI (`.slint`) ↔ Métier (`.rs`)
- `src/ui/main.slint` reste un chef d'orchestre léger : déclarations des propriétés/callbacks reliés à Rust et assemblage des sous-composants.
- Chaque composant `.slint` définit des valeurs par défaut pour pouvoir être compilé ou inspecté de façon autonome.
- Chaîne d'appel standard : `Bouton / Menu / Raccourci` → `Dialogue ou Menu dédié (.slint)` → `Callback MainWindow` → `Module métier (.rs)`.
- Toute modification de raccourci dans `shortcut_keyboard.slint` doit être répercutée dans l'onglet **Raccourcis clavier** de `dialog_help.slint`.

## 3. Règles métier & comportement UI
- **Focus et sélection des panneaux** :
  - Survoler un panneau l'active automatiquement.
  - La sélection d'un panneau inactif est masquée visuellement et **ignorée par toutes les actions** tant que le panneau n'a pas le focus, mais **mémorisée** et restaurée au retour du focus.
- **Détection des extensions (`src/file_entry.rs`)** :
  - Un dossier n'affiche **jamais** d'extension (`—` dans la colonne `EXT.`), même s'il contient un `.` dans son nom.
  - Pour un fichier, un point dans les **12 derniers caractères** est traité comme une extension uniquement s'il ne contient ni espace ni chiffre, sauf extension numérique connue (`7z`, `mp3`, `mp4`, `sqlite3`, `tar.bz2`, etc.).
- **Conflits & Glisser-déposer** :
  - Dans `dialog_conflict.slint`, l'action d'écrasement se nomme **`Écraser`**.
  - Le glisser-déposer démarre dès le premier clic-glisser sur une sélection existante et conserve son infobulle dynamique (`Copie en cours` / `Copier dans <dossier>`).

## 4. Bonnes pratiques de modification & shell (`Fish`)
- Préférer des commandes courtes et atomiques commençant par `cls; `.
- Vérifier systématiquement l'équilibre des accolades `{}` avant d'écrire un fichier `.slint` ou `.rs`.
- Lors d'un renommage ou d'une extraction, scanner globalement `src/` pour garantir qu'aucune référence obsolète ne subsiste.
