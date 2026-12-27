# Charte visuelle des boutons — FileMASTER Next

**Référence obligatoire pour toute nouvelle interface et toute modification de bouton.**

La référence visuelle validée par l'utilisateur est conservée dans :

`docs/references/REFERENCE_BOUTONS_FOCUS_NEON.png`

Cette image fait partie du projet. Elle doit être consultée avant de créer ou de modifier des boutons, menus d'action ou dialogues.

## Principe général

Tous les boutons de FileMASTER Next doivent partager une apparence et des comportements cohérents. Les règles doivent être centralisées dans un composant réutilisable (nom prévu : `FMButton`) plutôt que réimplémentées individuellement.

## États visuels

1. **Par défaut (action déclenchée par Entrée)**
   - Toujours visible avec un cadre permanent.
   - C'est l'action qui sera exécutée lorsque l'utilisateur appuie sur Entrée.
   - Le cadre doit rester visible même sans survol de la souris.

2. **Sélectionné / focus clavier**
   - Cadre lumineux de type néon, avec halo extérieur visible.
   - Couleur turquoise / bleu cyan pour les actions normales et principales.
   - Pour un bouton dangereux, le halo est rouge.
   - Le halo doit être suffisamment visible pour identifier immédiatement le contrôle qui recevra l'action clavier.

3. **Survol souris**
   - Mise en évidence visible dès que le pointeur entre sur le bouton : fond légèrement éclairci et contour turquoise renforcé.
   - Pour une action dangereuse, le survol renforce le contour rouge.
   - Le survol reste distinct du focus clavier : liseré lumineux plus discret, sans reprendre l'intensité du halo clavier.
   - Le retour visuel suit immédiatement le pointeur, sans nécessiter de clic.

4. **Inactif / désactivé**
   - Apparence grisée et atténuée.
   - Non cliquable et exclu de la navigation au clavier.

## Variantes sémantiques

- **Normale** : navigation et actions courantes, palette neutre.
- **Principale** : action importante ou validation, accent turquoise / bleu cyan.
- **Dangereuse** : suppression, destruction définitive et toute action irréversible ; palette rouge (fond, bordure et halo au focus).

Le rouge est réservé aux actions dangereuses. Une action dangereuse ne doit jamais utiliser le bleu comme couleur de mise en évidence principale.

## Règles d'interaction

- Le bouton par défaut et le bouton ayant le focus clavier sont deux notions distinctes : ils peuvent être différents.
- Le bouton par défaut conserve son cadre permanent ; le focus clavier ajoute le halo lumineux.
- Le focus clavier doit être visible sans intervention de la souris.
- Les touches Entrée et les flèches doivent agir dans le dialogue actif, sans transmettre les événements aux panneaux situés derrière.
- Les boutons désactivés ne doivent jamais être activés par Entrée, Espace ou clic.
- Conserver les mêmes conventions dans les barres d'outils, menus, menus contextuels, fenêtres de confirmation et boîtes de dialogue.

## Architecture attendue

Créer et maintenir un composant partagé `FMButton` avec, au minimum, les propriétés nécessaires pour définir :

- le libellé et éventuellement une icône ;
- la variante (`normal`, `primary`, `danger`) ;
- l'état activé / désactivé ;
- le focus clavier ;
- le statut de bouton par défaut ;
- la taille et l'infobulle si nécessaire.

Toute nouvelle commande doit utiliser ce composant ou respecter exactement cette charte si un contrôle Slint spécialisé est indispensable.

## Validation visuelle

Avant de considérer une interface comme cohérente, vérifier les quatre états (par défaut, focus clavier, survol souris, désactivé) et les trois variantes (normale, principale, dangereuse). Vérifier en particulier le halo rouge d'une action dangereuse sélectionnée.
