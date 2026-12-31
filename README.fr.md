# PdfScalpel

[English](README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | **Français** | [Deutsch](README.de.md) | [Русский](README.ru.md)

Un **éditeur PDF au niveau structurel** écrit en Rust : les modifications qui peuvent être faites sans toucher aux flux de contenu ne les décodent jamais, et lorsqu'un flux doit être modifié, vous disposez d'un aperçu complet et d'une vérification au lieu d'une réécriture aveugle. Fourni en outil en ligne de commande et en interface graphique native pour Windows, Linux et macOS.

« Scalpel » est à prendre au sens propre : **il modifie les objets PDF et les flux de contenu eux-mêmes, pas une réimpression virtuelle**. La précision s'accompagne de risques : chaque opération d'écriture est donc encadrée (voir [Garde-fous](#garde-fous)).

> Origine : réimplémentation en Rust des fonctionnalités décrites dans les [notes PdfToy](https://www.cnblogs.com/stronghorse/articles/14572080.html) de strnghrs. PdfToy n'a jamais été open source ; ce projet ne rétro-ingénierie pas ses binaires. Comparaison détaillée : [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) (documentation actuellement en chinois).

## Démarrage rapide

**Windows, double-clic :** téléchargez `PdfScalpel-<version>-win64.zip` depuis [Releases](https://github.com/xylinkun/PdfScalpel/releases), décompressez-le et lancez `PdfScalpel-GUI.exe`. Déposer un PDF sur cet exe fonctionne aussi (une détection de filigrane est lancée automatiquement).

Ou via [Scoop](https://scoop.sh) (dépôt extras) :

```powershell
scoop bucket add extras
scoop install extras/pdfscalpel
```

**Ligne de commande :**

```bash
PdfScalpel                      # sans argument = ouvrir l'interface
PdfScalpel info book.pdf        # pages, tailles, chiffrement, métadonnées
PdfScalpel wm detect book.pdf   # lister les filigranes candidats et les raisons
PdfScalpel wm remove book.pdf --id 1 -o clean.pdf
PdfScalpel --lang fr info book.pdf   # n'importe quelle commande dans une autre langue
```

**Compiler depuis les sources :**

```bash
cargo build --release          # interface graphique incluse par défaut
cargo build --release --no-default-features   # ligne de commande uniquement
```

Sous Linux, l'interface graphique nécessite `pkg-config` et les paquets de développement X11/GL (voir [docs/build.md](docs/build.md)).

**Optionnel : bibliothèque pdfium.** Seuls ces usages en ont besoin : PDF → image, vérification de rendu, aperçu de page et **lecteur PDF** dans l'interface, et vignettes des candidats filigrane. Ordre de recherche : `PDFIUM_LIBRARY_PATH` → `libs/` à côté de l'exécutable → `./libs` → répertoires système. Le dépôt fournit `libs/pdfium.dll` pour Windows. Tout le reste fonctionne sans elle, avec un message clair dans les zones d'aperçu.

## Commandes

| Groupe | Commandes | Rôle |
| --- | --- | --- |
| Inspection | `info` / `check` / `check --render` / `fonts` | Infos de base, contrôle structurel, contrôle de rendu, liste des polices |
| Géométrie | `unify` / `crop` / `rotate` | Taille de page unifiée (sans perte), rognage en mm, rotation |
| Assemblage | `extract` / `split` / `merge` | Extraction de pages, fractionnement, fusion de plusieurs fichiers |
| Images | `images2pdf` / `images export` / `pdf2img` | Images → PDF, extraction sans perte des images intégrées, PDF → PNG |
| Propriétés | `meta export` / `meta import` / `decrypt` | Aller-retour TSV des propriétés, déchiffrement par mot de passe |
| Signets | `bookmarks export` / `bookmarks import` | Export des signets en TSV, réimport après modification |
| Filigranes | `watermark` / `pagenum` / `wm detect` / `wm remove` | Ajout de filigrane texte, numéros de page, détection, suppression |
| Flux de contenu | `stream dump` / `stream replace` | Voir le texte des flux, remplacement par expression régulière |
| Interface | `gui` / `PdfScalpel-GUI` | Fenêtre egui native, prise en charge du glisser-déposer |

Les commandes par lot acceptent plusieurs fichiers ou un dossier. Options et exemples : [docs/commands.md](docs/commands.md).

## Garde-fous

1. **Les modifications ordinaires peuvent écraser sur place, les opérations destructrices jamais.** Sans `-o`, un nouveau fichier suffixé est créé à côté de l'original. `wm remove`, `stream replace`, `bookmarks import`, `images2pdf` et l'export TSV/texte vers un PDF refusent toujours le même chemin ; `--force` ne contourne pas cette règle.
2. **La suppression est classée d'abord, vous choisissez ensuite.** Sans sélection, `wm remove` liste seulement les candidats. Les « logos/entêtes présumés » sont protégés par défaut et les filigranes d'annotation conservés, sauf `--remove-annots`.
3. **Les pages qui deviendraient vides sont ignorées** et signalées dans le rapport.
4. **`--dry-run` disponible partout.** Le remplacement regex ajoute `--expect N` (vérification du nombre de correspondances), une relecture du fichier écrit et, en option, `--render-check`.
5. Les flux de contenu sont comparés **octet par octet**, sans aller-retour UTF-8 avec perte.

## Interface

Neuf onglets : **Inspecter**, **Pages**, **Images → PDF**, **Propriétés / Déchiffrer**, **Suppression de filigrane**, **Filigrane · Numéros de page**, **Flux de contenu**, **Signets**, **Lecteur PDF**.

- **Lecteur PDF** (ouvert par défaut) : vues simple / double / livre, zoom 25 %–300 %, Ctrl+molette, rendu et cache à la demande ; nécessite pdfium.
- **Pages** (atelier PdfPageStudio intégré) : plan d'édition par fichier, annuler/rétablir/réinitialiser, cache de vignettes ; sélection rapide 3×3 (première, dernière, extrémités, 2 premières, 2 dernières, impaires, paires, tout, inverser) et plages personnalisées (`1-3,5,8-`, `-1`, `-2--1`) ; grille de vraies vignettes PDF (clic / Ctrl / Maj, glisser pour réordonner, Ctrl+molette pour la taille 96–240 pt) ; supprimer la sélection (au moins 1 page), garder la sélection, extraire en nouveau PDF, déplacer au début/à la fin, historique ; enregistrement par défaut `<nom>_edited.pdf`, confirmation avant écrasement, remplacement atomique et vérification du nombre de pages. Les outils « Géométrie / fusion des pages… » sont dans une boîte de dialogue en haut de l'onglet.
- **Suppression de filigrane** : tableau des candidats (n°, rôle, type, contenu/vignette, page/total, score, raisons), rien de coché par défaut ; filtres déroulants par en-têtes (rôle, type, contenu) et filtre « le texte contient » insensible à la casse ; aperçu de page avec cadres bleus (non cochés) et rouges (sélectionnés) ; vignettes réelles pour les images.
- **Flux de contenu** : formulaire (plage, nombre attendu, regex, remplacement, sortie) ; « Aperçu des correspondances » puis « Exécuter le remplacement » ; refuse d'écraser l'entrée.
- **Signets** : édition directe du niveau, du titre, de la page et du repli ; ajout frère/enfant, déplacement, validation puis enregistrement en nouveau PDF.

L'interface utilise un thème clair d'outil de bureau : surfaces gris clair neutre `#F3F3F3`, cartes blanches arrondies, un seul bleu d'accent `#0067C0`, états de survol/appui/focus cohérents. Les polices système sont choisies selon la langue (Segoe UI pour latin/cyrillique, Microsoft YaHei / JhengHei pour le chinois, Yu Gothic / Meiryo pour le japonais, Noto CJK / PingFang ailleurs) ; l'absence de police CJK est signalée dans le journal.

## Langues

Interface, aide CLI, messages et journaux sont disponibles en **English (par défaut), 简体中文, 繁體中文, 日本語, Français, Deutsch, Русский**.

- Changez à tout moment via le menu de langue en haut à droite de l'interface ; le choix est mémorisé.
- Ou pour une session : `PdfScalpel --lang zh-CN …`, `PdfScalpel-GUI.exe --lang ja`, ou la variable `PDFSCALPEL_LANG=ru`.
- `--help` et la sortie CLI ordinaire suivent le même réglage.
- Les formats de fichiers de données (TSV de propriétés, TSV de signets et leurs en-têtes) **ne sont pas localisés** et restent au format chinois d'origine pour la compatibilité.

## Licence

Hors composants tiers signalés séparément, ce projet est publié sous **GNU General Public License v3.0 only (GPL-3.0-only)** ; voir [LICENSE](LICENSE). Copyright (C) 2026 Kun Lin.

Le fichier fourni `libs/pdfium.dll` est le composant tiers PDFium (BSD-3-Clause) ; voir [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Documentation

| Fichier | Contenu |
| --- | --- |
| [docs/commands.md](docs/commands.md) | Toutes les commandes, options et exemples |
| [docs/design.md](docs/design.md) | Architecture, modules, redimensionnement sans perte, détection de filigranes |
| [docs/verification.md](docs/verification.md) | Mesures et commandes de reproduction |
| [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) | Comparaison fonction par fonction avec PdfToy |
| [docs/build.md](docs/build.md) | Compilation sur les trois plateformes et dépendances |
| [docs/porting-windows.md](docs/porting-windows.md) | Spécificités Windows et vérification de compilation croisée |

*(La documentation détaillée dans `docs/` est actuellement en chinois.)*
