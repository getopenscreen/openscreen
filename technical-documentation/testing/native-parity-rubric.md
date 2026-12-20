# Grille objective de parité visuelle et fonctionnelle (OpenScreen V3 natif)

Ce document est la **référence stricte** utilisée lors des revues de captures d'écran multi-OS (`Windows`, `Linux`, `macOS`) par rapport à la référence **v2.5 Electron** et au **SSOT Rust** (`openscreen-core` / `openscreen-app`).

**Règle d'or :** un écart ne peut être classé **`ADAPTATION NATIVE`** que s'il entre dans **au moins un des 4 cas légitimes** de la section 1 **et** ne viole **aucune des 7 règles éliminatoires** de la section 2. Dans le cas contraire, il est automatiquement classé **`ÉCART / BUG`**.

---

## 1. Adaptations natives légitimes (4 cas autorisés)

1. **Chrome et matériaux OS** : boutons de fenêtre (feux tricolores à gauche sur macOS vs Min/Max/Close à droite sur Windows/Linux), matériaux natifs (Liquid Glass macOS, Mica/Win32, GTK4/Libadwaita), rendu de police système, anneaux de focus OS.
2. **Contrôles système standards** : menus déroulants natifs (`NSPopUpButton` / `GtkDropDown` / Win32), sélecteurs de fichiers/couleurs OS, scrollbars natives, interrupteurs natifs — **à condition que la liste d'options, l'état actif et le comportement soient identiques**.
3. **Conventions clavier et plateforme** : `Cmd` (macOS) vs `Ctrl` (Windows/Linux), ordre natif des boutons d'action/validation dans les dialogues.
4. **Contraintes OS documentées dans `AGENTS.md`** : ex. absence du bouton *Source* sur Linux Wayland (portail XDG ScreenCast) ou picker système Apple sur macOS 15.2+.

---

## 2. Règles éliminatoires — Écarts illégitimes (`ÉCART / BUG`)

Toute violation de l'une de ces 7 règles interdit le classement `ADAPTATION NATIVE` :

| # | Règle objective | Critère mesurable | Exemples de violation |
| --- | --- | --- | --- |
| **1** | **Dégradation d'icône métier** | Remplacer un pictogramme spatial/métier v2.5 par une icône générique, du texte seul ou des flèches Unicode | Grille `↖ ↑ ↗` + `•` au lieu du mini-écran 8 positions ; icônes Lucide génériques sur les presets PiP ; 7 flèches identiques dans `Cursor style` |
| **2** | **Cardinalité / catalogue différent** | Le nombre d'options, onglets, presets ou actions diffère de v2.5 / SSOT Rust | 9 positions caméra au lieu de 8 ; ratios `3:4`/`21:9` au lieu de `4:5`/`16:10`/`10:16` ; `Save Diagnostics` ou `Silero VAD` absent |
| **3** | **Visibilité / état conditionnel faux** | Un contrôle est visible, cliquable ou actif alors qu'il doit être masqué, replié ou désactivé | `Export` actif sur un projet à 0 clip ; `Show cursor` OFF non replié ; contrôles webcam visibles en `No webcam` |
| **4** | **Géométrie / respiration cassée** | Pilules collées sans espace (`< 2px`), élément rogné, texte tronqué ou contrôle chevauché par une scrollbar/tooltip/bord | Pilules de timeline collées ; scrollbar horizontale coupant le bas des clips ; boutons `Sync mode` coupés ; `Revert to original` hors viewport |
| **5** | **Code couleur sémantique ou icône d'état faux** | La couleur de piste ou l'icône d'état contredit v2.5 ou l'état réel | Piste audio verte au lieu de rose/magenta ; icône `||` + point rouge en état pause ; mauvais bouton surligné (`Drift` au lieu d'`Aurora`) |
| **6** | **Défaut / plage / unité divergent du SSOT** | Valeur par défaut, min/max ou unité ≠ `crates/openscreen-app/src/catalogs.rs` / `openscreen-core` | `Padding 45%` / `Roundness 12px` au lieu de `50% / 40px` ; `Mirror webcam` ON par défaut ; modèle `OpenRouter` ≠ `anthropic/claude-3.5-sonnet` |
| **7** | **Libellé métier faux ou contradictoire** | Le texte affiché contredit l'état ou l'action | `Distance from bottom` lorsque l'ancre `Top` est active ; en-tête `Clip` pour un effet shader ; `Delete` au lieu de `Bring this part back` ; raccourcis `M`/`V` divergents |

---

## 3. Niveaux de sévérité (`ÉCART / BUG`)

- **`P0`** : fonctionnalité ou état majeur manquant, bloquant ou trompeur (ex. `Export` actif sur projet vide, toolbar contextuelle absente, notice no-webcam absente).
- **`P1`** : régression visuelle `before/ → after/`, contrôle erroné, mauvaise cardinalité/état conditionnel, clipping de contrôle interactif ou dégradation d'icône métier.
- **`P2`** : défaut de finition mesurable (arrondi mineur, ordre secondaire, contraste de chrome secondaire, manque de respiration locale).

## 4. Séparation stricte des artefacts de harnais (`NON CAPTURÉ / HARNAIS`)

Ne jamais compter comme bug produit :
- PNG manquant faute de flag CLI QA ou d'état transitoire non scriptable.
- Couche GPU (`CAMetalLayer` / WebGL) omise par un fallback de capture ad-hoc sans permission TCC.
- Ressource absente uniquement dans un tarball de capture incomplet (ex. `public/wallpapers/` non copié).

*Toute note de harnais doit être documentée explicitement avec sa cause technique pour ne jamais masquer une vraie régression.*
