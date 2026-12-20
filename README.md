# Tandas Libre

[Publication : procédure et avancement du projet](PUBLICATION.md)

[![Licence : GNU GPL v3 ou ultérieure](https://img.shields.io/badge/licence-GPL--3.0--or--later-blue)](LICENSE)

[♡ Soutenir Tandas Libre sur Ko-fi](https://ko-fi.com/fabiengrignoux)

Si Tandas Libre vous accompagne en milonga, votre soutien m’aide à enrichir le catalogue et à améliorer les outils de musicalisation. Le montant est libre, ponctuel ou mensuel. Tandas Libre restera gratuit pour tous. Merci ! — Fabien

La fenêtre de soutien s’ouvre au premier lancement de chaque mois. Cochez **Ne plus afficher au démarrage** pour désactiver ce rappel. Les cœurs près des paramètres permettent de rouvrir la fenêtre et de réactiver le rappel en décochant la case. Cliquez sur **Soutenir sur Ko-fi** pour choisir votre montant dans le navigateur.

## Licence

© 2026 Fabien Grignoux. Le code de Tandas Libre est distribué sous la [GNU GPL version 3](LICENSE) ou, à votre choix, toute version ultérieure, sans aucune garantie. Les composants tiers, les photographies et les données du catalogue conservent leurs licences respectives.

Cliquez sur le logo de l’application ou, sur macOS, choisissez **Tandas Libre → À propos de Tandas Libre** pour consulter la version, la licence et le lien vers le code source.

## Utilisation

Catalogue de tango en Rust (Rune, `rune-kit` et SQLite). Ouvrir `dist/Tandas Libre.app` sur le Mac de développement, ou copier cette application dans le dossier Applications. La base et les vignettes sont intégrées au binaire. Le bouton **Photo credits**, en bas de la grille des orchestres, donne accès aux crédits et aux licences.

Le catalogue se trouve dans l’onglet **Découverte** (**Discover** en anglais). L’application s’ouvre sur **Tangos**. L’ordre par défaut est **Tangos**, **Cortinas**, **Tandas**, **Diffusion**, **Découverte**. Faire glisser les onglets pour changer leur ordre ; Tandas Libre le mémorise. L’interface démarre en anglais par défaut. Dans **Settings → Language**, choisir **Français**, **English** ou **Español**.

Choisir un orchestre dans la grille classée par rang, ou saisir un titre, un orchestre ou un chanteur dans la recherche globale. Le filtre **Orchestra** permet de limiter les résultats à un orchestre. Les mots peuvent correspondre à plusieurs champs d’un même morceau. La flèche à côté du titre ramène à la grille. L’onglet ne montre que les enregistrements dont `is_user_track` vaut `0`.

Les deux bornes de la période sont incluses ; saisir l’année ou utiliser les flèches du champ pour l’ajuster. Le filtre **Instrumental** utilise le classement du morceau. Sans chanteur renseigné, un morceau est instrumental par défaut. Dans la fiche, à l’import ou en modification par lots, choisir **Chanté** si le chanteur est inconnu. Choisir **Instrumental** masque le champ des chanteurs et retire les crédits de ce morceau à l’enregistrement. En modification par lots, l’ajout d’un chanteur reclasse le morceau comme chanté.

Dans **Découverte**, les boutons d’écoute en ligne s’affichent directement pour les morceaux sans fichier disponible. Pour les morceaux disponibles, les actions de gestion restent accessibles par un clic droit sur la ligne. Par défaut, seul YouTube est proposé. Dans **Paramètres → Général → Liens d’écoute en ligne**, activer ou désactiver YouTube, Spotify, Deezer et Apple Music individuellement. Dans **Découverte** et **Tangos**, le filtre **Note** sélectionne un nombre exact d’étoiles ou les pistes sans note.

Au même endroit, **URL personnalisée** permet d’ajouter un bouton de lien vers un autre site. Activer l’option et enregistrer le début de l’URL, par exemple `https://example.com/search?q=`. L’application y ajoute le nom de l’orchestre et le titre du morceau, séparés par `%20`.

La roue dentée ouvre les paramètres (⌘, sur macOS). Choisir le dossier de la bibliothèque musicale et les sorties pour l’écoute et la diffusion. Ces choix sont conservés dans la base SQLite. Le bouton casque et **Ajouter à la diffusion** cherchent les fichiers dont le nom contient le titre et dont le nom ou un sous-dossier indique l’orchestre sélectionné. Si plusieurs fichiers correspondent, Tandas Libre propose de choisir une version. Dans le lecteur de préécoute en bas de la fenêtre, cliquer ou faire glisser le curseur sur la barre pour choisir un passage du morceau. L’icône de dossier permet de retrouver le fichier.

Dans **Diffusion**, faire glisser les pistes pour ordonner la file. Le bouton **Actions de la piste** permet de marquer les cortinas en bleu et de retirer une piste après confirmation. La piste en cours ne peut être ni déplacée ni retirée. Les titres en double sont signalés en rouge et les morceaux joués en gris. Les commandes de lecture sont au centre du lecteur. L’icône de haut-parleur à droite du lecteur ouvre le volume de diffusion. Dans le panneau de droite, régler le fondu et la pause entre les morceaux, ou enregistrer la file comme nouvelle playlist dans **Tangos**. La pause entre les morceaux s’applique aux fins naturelles ; les commandes de changement de piste l’ignorent.

Pour importer une playlist **foobar2000**, choisir **Importer des playlists** et sélectionner le fichier `.fpl` exporté ou un fichier `.fplite` du dossier `playlists-v2.0`. L’ordre et les répétitions sont conservés. Si le format FPL est incompatible, exporter la playlist en M3U8 depuis foobar2000. Les chemins Windows ne sont pas automatiquement convertis en chemins macOS.

Dans le panneau **Sets précédents**, charger une ou plusieurs playlists M3U, M3U8, PLS, XSPF, WPL, FPL ou FPLITE. Les titres identiques ou similaires sont signalés en orange, avec la playlist précédente, l’artiste et le titre. Les playlists de comparaison sont conservées uniquement pendant la session.

Dans **Diffusion**, cliquer ou faire glisser le curseur du lecteur pour changer la position de lecture. Le bouton casque de chaque piste préécoute sa version sur la sortie d’écoute. Le réglage **Fondu auto des cortinas**, désactivé par défaut, peut déclencher un fondu à une position réglable dans les cortinas (30 secondes par défaut).

## Amélioration du son

La restauration locale se trouve dans **Réglages de la piste → Amélioration du son** et nécessite `ffmpeg` et `ffprobe` (sur macOS : `brew install ffmpeg`). **Analyser le signal** propose trois préréglages ajustables. **Télécharger et installer les modèles IA** ajoute le diagnostic IA (BEATs et SQUIM).

L’installation des modèles musicaux et de restauration nécessite Internet. Tandas Libre installe automatiquement son moteur d’analyse dans le dossier de données de l’utilisateur, sans installation préalable de Python ni droits administrateur. Les tailles des modèles excluent ce moteur et ses bibliothèques. Systèmes pris en charge pour une nouvelle installation : Linux x64 ou ARM64 avec glibc 2.28 ou ultérieure, Windows x64 et macOS 14 ou ultérieur sur Apple Silicon. En cas d’interruption, choisir **Réessayer** dans **Modèles locaux**. Les modèles déjà téléchargés, y compris par PerfectSound, sont réutilisés après vérification. L’analyse reste sur la machine et fonctionne hors connexion.

**Créer les rendus Fidèle et Moderne** ouvre le lecteur de comparaison : choisir un passage puis basculer entre Original, Fidèle, Moderne et Bruit retiré sans perdre sa position. Le volume des aperçus est ajusté pour la comparaison ; l’export conserve le niveau du master. La copie restaurée peut être enregistrée en **MP3 à 320 kb/s** ou en **WAV 24 bits** à côté de l’original. **Remplacer l’original** conserve son format et demande confirmation. Dans **Lecture**, choisir la version pour ce morceau. Le réglage global **Toujours prendre les morceaux restaurés** donne priorité aux restaurations disponibles sans effacer ces choix individuels.

## Prototype de classification audio

`scripts/evaluate-track-types.py` mesure la qualité d’une suggestion **Tango**, **Vals**, **Milonga** ou **Neo** (tango électronique). Il analyse deux extraits par morceau avec BEATs et mesure la périodicité des attaques. Le catalogue est ouvert en lecture seule et aucun fichier audio n’est envoyé. Le prototype s’exécute en ligne de commande ; il ne propose pas encore de type à l’import.

Après installation des modèles IA de restauration et de `ffmpeg`, lancer depuis la racine (exemple macOS) :

```sh
ps_dir="$HOME/Library/Application Support/PerfectSound"
"$ps_dir/tandas-libre-analysis-v2/venv/bin/python" -B scripts/evaluate-track-types.py \
  --weights "$ps_dir/models-v2/beats.pt" \
  --db "$HOME/Library/Application Support/TangoDB/tangodb.sqlite" \
  --labels /chemin/vers/types-verifies.tsv
```

Le TSV facultatif a trois colonnes séparées par une tabulation, `path`, `artist` et `type`. Il permet d’ajouter des fichiers ou de corriger les étiquettes du catalogue pour le test. Préciser le même nom d’artiste ou d’orchestre pour toutes ses pistes, utiliser `Outside` pour les exemples hors des quatre types et fournir au moins trois artistes distincts par type. Pour écarter les pistes non vérifiées d’un orchestre, répéter `--exclude-orchestra NOM`. `--cache DOSSIER` conserve localement les caractéristiques dérivées pour accélérer une nouvelle mesure.

Chaque orchestre est testé avec un modèle entraîné sans ses morceaux. Le rapport indique les confusions entre types et, pour plusieurs seuils, la proportion de morceaux qui reçoivent une suggestion, la part de suggestions correctes et les suggestions faites sur des morceaux hors répertoire.

## Installation et mises à jour sur macOS

1. Téléchargez le `.dmg` depuis les [versions de Tandas Libre](https://github.com/fgrx/tandaslibre/releases) : `macos-arm64` pour une puce Apple, `macos-x86_64` pour un Mac Intel.
2. Ouvrez le `.dmg` et glissez **Tandas Libre** dans **Applications**.
3. Si macOS indique qu’il ne peut pas vérifier l’app, essayez de l’ouvrir une première fois, puis allez dans **Réglages Système → Confidentialité et sécurité → Ouvrir quand même**. Faites-le uniquement pour un téléchargement issu de la page officielle. L’app utilise une signature locale et n’est pas notarisée ; macOS peut redemander cette autorisation après une mise à jour.

### Mises à jour sur macOS, Windows et Linux

Dans les versions installées, ouvrez **Paramètres → Général → Mises à jour de l’application**. Par défaut, Tandas Libre recherche les versions stables au démarrage puis toutes les 24 h. Vous pouvez désactiver cette recherche automatique ou lancer une vérification avec **Rechercher des mises à jour**.

L’alerte attend la fin de la diffusion. Choisissez **Télécharger la mise à jour**, puis **Installer et redémarrer** après vérification du fichier. **Plus tard** masque l’alerte ; **Ignorer cette version** mémorise le choix. Les réglages restent accessibles. Avant de quitter, Tandas Libre sauvegarde la base dans `backups/before-update.sqlite` à côté de la bibliothèque. Une seconde copie `backups/before-migration.sqlite` protège la bibliothèque par défaut au premier lancement d’une nouvelle version.

Le paquet DEB demande une autorisation système. Sur Mac, placez l’app dans Applications avant de lancer une mise à jour. Si le système bloque le remplacement, utilisez l’installateur des [versions officielles](https://github.com/fgrx/tandaslibre/releases). Pour publier les fichiers et leur manifeste signé, suivre la [procédure de publication](PUBLICATION.md).

### Actualiser le catalogue Découverte

La recherche de mises à jour de l’application vérifie aussi le catalogue. Si une nouvelle version est disponible, choisissez **Télécharger le catalogue**. Les versions installées sur la bibliothèque par défaut vérifient la signature du catalogue téléchargé et l’appliquent au lancement suivant, sans réinstaller le logiciel.

Tandas Libre conserve vos modifications personnelles et vos playlists. Avant la fusion, une copie de la base est enregistrée dans `backups/before-catalogue.sqlite` à côté de la bibliothèque. Si la fusion échoue, les changements sont annulés. Vous pouvez relancer la recherche depuis les paramètres.

## Compilation

Avec Rust stable et les outils de compilation de la plateforme :

```sh
cargo run --locked --release
```

Sur Windows, utiliser la chaîne Rust MSVC et les outils de compilation Visual C++. Sur Linux, prévoir les [prérequis de compilation de Rune](https://github.com/anomalyco/rune/blob/c8424ac797a2a7097a3530607c9ecadef37deec6/crates/rune/README.md), les en-têtes ALSA et un portail de bureau pour le sélecteur de dossier. SQLite est compilé avec le projet.

Au premier lancement, Tandas Libre copie le catalogue embarqué dans son dossier de données utilisateur (`~/Library/Application Support/TangoDB/` sur macOS), puis réutilise cette copie et ses paramètres aux lancements suivants. Pour utiliser une autre base de même schéma sans recompiler, indiquer son chemin et s’assurer qu’elle est accessible en écriture :

```sh
cargo run --locked --release -- /chemin/vers/tangodb.sqlite
```

Les morceaux de **Découverte** sont stockés dans `builtin_tracks`, ceux de la bibliothèque personnelle dans `tracks`. À l’ouverture d’une ancienne base, la migration conserve les identifiants et les associations. Un morceau du catalogue reste dans `builtin_tracks` même si un fichier local lui correspond. La vue `all_tracks` permet de consulter les deux tables, par exemple pour retrouver les morceaux d’une diffusion.

La révision 11 du catalogue intègre 15 097 enregistrements classiques de [Tango Discographies](https://github.com/sericson0/tango-discographies) (Sean Ericson, 2026, [licence MIT](discography/classics/LICENSE-Tango-Discographies.txt)). La [documentation du catalogue](discography/classics/README.md) décrit le rapprochement avec MusicBrainz et les fiches écartées. La mise à jour remplace les anciennes fiches classiques inutilisées. Les fiches associées à des fichiers, listes, tandas, tags ou réglages personnels gardent leurs identifiants. Le nombre de fiches peut donc varier selon l’installation.
