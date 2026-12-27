# Cahier des charges — FileMASTER Next

## Objectif

Créer un gestionnaire de fichiers moderne en Rust + Slint, entièrement en français,
compatible Windows et Linux, successeur fonctionnel de FileMASTER.

L’interface est déclarée en fichiers `.slint` et compilée via `slint-build`. La logique métier
reste dans des modules Rust indépendants de la présentation.

## Interface

- Deux panneaux indépendants côte à côte.
- Navigation clavier et souris.
- Barre de chemin par panneau.
- Colonnes : nom sans extension, extension, type, taille, date.
- Répertoires clairement distingués des fichiers.
- Thèmes clair/sombre et colonnes configurables à prévoir.
- Zone de prévisualisation réservée dans l'architecture, sans moteur d'aperçu dans la première étape.

## Navigation

- Répertoire courant indépendant pour chaque panneau.
- Historique précédent/suivant indépendant.
- Mémorisation par répertoire du dernier élément visité/sélectionné.
- Au retour dans un répertoire déjà visité, restaurer le focus sur le dernier élément.
- Conserver autant que possible sélection et position de défilement après actualisation et opérations.
- Les éléments supprimés ou déplacés ne doivent pas empêcher le retour.

## Glisser-déposer

Règle par défaut :
- À l'intérieur d'un même panneau : déplacer.
- D'un panneau à l'autre : copier.
- Clic droit pendant le glisser-déposer : proposer Copier, Déplacer, Annuler.
- Prévoir le glisser-déposer avec l'explorateur Windows et les gestionnaires de fichiers Linux.

Les opérations inter-supports doivent être réalisées comme copie, vérification, puis suppression de la source.
Le comportement natif complet reste à implémenter et tester sur les deux plateformes.

## Filtres

- Règles positives `+` et négatives `-`.
- Motifs avec jokers : `*` = zéro ou plusieurs caractères ; `?` = exactement un caractère.
- Plusieurs règles cumulables.
- Même moteur de correspondance pour filtre et recherche.
- Filtres indépendants par panneau.
- Sensibilité à la casse configurable à terme.
- Les filtres masquent les éléments, ne les suppriment jamais.

Exemples :
- `+ *.adf`
- `+ *.lha`
- `- *backup*`
- `- *_old.*`

## Recherche récursive

- Recherche depuis le répertoire courant dans tous ses sous-répertoires.
- Motifs `*` et `?`.
- Résultats avec chemin complet.
- Ouvrir le répertoire contenant le résultat et sélectionner le fichier.
- Annulation, progression et exécution asynchrone à développer.
- Gestion des erreurs d'accès et des liens symboliques à définir.

## Colonnes et classification

- Colonne Nom sans extension.
- Colonne Extension séparée.
- Colonne Type.
- Taille et date.
- Les dossiers ne sont pas découpés en extension.
- Détection initiale basée sur l'extension, insensible à la casse.
- Types initiaux : Répertoire, Archive, Texte, Image disque, Image, Audio, Vidéo, Autre.
- Classification extensible ; détection par signature (« magic bytes ») ultérieure.

Extensions initiales envisagées :
- Archives : zip, ace, rar, arj, 7z, tar, gz, bz2, xz, lha, lzh.
- Texte : txt, html, htm, css, xml, json, csv, md, log.
- Images disque : adf, adz, dms, iso, img.
- Images : png, jpg, jpeg, gif, bmp, webp, tif, tiff.
- Audio/vidéo : premières extensions courantes, liste à enrichir.

## Archives

Une archive doit se comporter comme un répertoire virtuel :
- Entrer dans l'archive.
- Copier/coller entre disque et archive.
- Copier/coller entre archives.
- Supprimer, renommer, créer des dossiers et extraire selon les capacités du format.
- Archives imbriquées à prévoir.
- Ne pas corrompre l'archive en cas d'échec : écriture temporaire, validation, remplacement.
- Chaque format annonce explicitement ses capacités.

Formats ciblés : ZIP, 7Z, RAR, ACE, ARJ, LHA/LZH, TAR, GZ, BZ2, XZ.
La lecture et surtout la modification ne sont pas garanties pour tous les formats ; vérifier les bibliothèques et licences avant intégration.

## Prévisualisation

Prévoir une zone et une interface de greffons indépendantes :
- Texte, images, PDF, archives, audio/vidéo et formats Amiga à étudier.
- Pas de moteur de prévisualisation activé dans cette première archive.

## Internationalisation

- Français comme langue initiale et langue de toute l'interface livrée.
- Aucune chaîne anglaise technique visible dans l'interface.
- Architecture permettant d'ajouter d'autres langues plus tard.

## Qualité et portabilité

- Rust stable.
- Slint pour l'interface.
- Logique métier indépendante de l'interface.
- Tests unitaires des jokers, extensions, classification et navigation.
- Vérification de compilation et tests sur Windows et Linux.
- Gestion des chemins et permissions propres à chaque système.


## Arborescence et suppression sécurisée (V68)

- Chaque panneau présente une barre d'arborescence sur toute la largeur de l'indicateur de chemin : flèche déroulante, puis chaque niveau du chemin courant sous forme de segment cliquable.
- Le menu déroulant est intitulé « Arborescence » et permet de choisir les volumes et points de montage disponibles.
- La suppression standard envoie les éléments à la corbeille système. Une action distincte permet la suppression définitive.
- `Suppr` ouvre la confirmation avec la corbeille comme choix initial. `Maj+Suppr` ouvre la confirmation avec la suppression définitive présélectionnée.
- Les boîtes de dialogue et menus modaux doivent intercepter les événements clavier afin qu'Entrée/Echap ne déclenchent jamais une action sur le fichier sous-jacent.
- La gestion de la corbeille s'appuie sur la bibliothèque multiplateforme `trash` pour Windows et Linux (macOS également pris en charge).
