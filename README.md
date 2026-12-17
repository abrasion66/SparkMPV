# ⚡ SparkMPV

Un lecteur multimédia rapide, léger et moderne pour Linux développé en **Rust** avec **egui / eframe** et **libmpv2** (accélération matérielle GPU).

> 💡 **SparkMPV** est fortement inspiré de **SparkPlayer**, dont il reprend l'esprit d'ergonomie rapide, modulaire et orientée clavier.

---

## ✨ Fonctionnalités principales

- **Rendu vidéo GPU natif (`libmpv2` + OpenGL)** : lecture fluide avec prise en charge de l'accélération matérielle (`auto-safe`) et affichage d'une mire personnalisée à l'arrêt ou en pause.
- **Interface en 4 panneaux modulaires** :
  1. **Explorateur de fichiers (`explorer.rs` & `search.rs`)** : accès rapide aux volumes Linux montés (`/proc/mounts`), navigation au clavier avec mémorisation de position, renommage en ligne, suppression sécurisée, recherche récursive instantanée (`+mot1 mot2 -exclure`) et glisser-déposer.
  2. **Liste de lecture intelligente (`playlist.rs`)** : ajout direct ou par dossier, tri, et bouton **`+ Similar`** pour détecter et ajouter automatiquement les épisodes d'une même série ou saga.
  3. **Lecteur vidéo (`player.rs` & `fullscreen*.rs`)** : mode fenêtre étendue, plein écran (`f`), et mode plein écran immersif avec contrôles et playlist en surimpression (`Ctrl + F`).
  4. **Médias, Sous-titres & VU-Mètre temps réel (`other.rs` & `vu_meter.rs`)** : sélection des pistes audio, sous-titres et chapitres, accompagnée d'un analyseur audio temps réel (**Spectrum** & **Onde** via capture PCM PipeWire/PulseAudio).
- **Barre supérieure dynamique (`menu.rs`)** : affichage du titre du média en cours avec animation de rotation 3D sur axe horizontal.
- **Système de traduction externe (`lang.rs`)** : chargement dynamique de fichiers `.lang` depuis le dossier `language/`.

---

## ⌨️ Raccourcis clavier

| Touche | Action |
| :--- | :--- |
| **`Espace`** | Lecture / Pause |
| **`f`** | Basculer Fenêtre étendue / Plein écran |
| **`Ctrl + F`** | Plein écran avec contrôles et playlist en surimpression |
| **`Flèche Gauche / Droite`** | Navigation dossiers (Explorateur) / Reculer ou Avancer |
| **`Flèche Haut / Bas`** | Naviguer dans la liste active |
| **`Entrée`** | Ouvrir le dossier ou lancer la lecture |
| **`S`** | Ouvrir la recherche récursive dans l'Explorateur (`+inclure -exclure`) |
| **`Suppr`** | Supprimer les éléments sélectionnés dans l'Explorateur |
| **`Clic droit`** | Menu contextuel (Renommer / Supprimer) |
| **`q`** | Quitter l'application |

---

## 🛠️ Prérequis & Compilation (Linux)

### Dépendances système
Assurez-vous d'avoir installé **Rust (`cargo`)**, les bibliothèques de développement **`libmpv`**, ainsi que **`parec`** (fourni par `pipewire-pulse` ou `pulseaudio-utils`) pour le VU-mètre temps réel :

```bash
# Arch Linux / Manjaro
sudo pacman -S rust mpv pipewire-pulse

# Ubuntu / Debian
sudo apt install cargo libmpv-dev pulseaudio-utils
```

### Lancer SparkMPV
```bash
git clone https://github.com
cd SparkMPV
cargo run --release
```

---

## 📄 Licence

Projet développé par **[abrasion66](https://github.com)**.
