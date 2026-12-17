# Publication de Tandas Libre

Feuille de route et procédure de reprise. Cocher une étape après vérification,
en précisant la version ou le résultat utile. Première cible : `0.2.0-beta.1`.
La version locale `0.1.0` ne correspond pas à une publication GitHub existante.

## 1. Fondations — en cours

- [x] Confirmer le dépôt public `fgrx/tandaslibre` et installer `gh` et Minisign sur le Mac.
- [x] Utiliser `Cargo.toml` comme référence pour la version, le tag et le canal.
- [x] Valider et rendre les notes FR, EN, ES ; tester la préparation et le retour arrière.
- [x] Vérifier `cargo check --locked` sur Mac Apple Silicon et en cible Intel.
- [x] Vérifier la cible Windows x64 MSVC depuis macOS avec `cargo xwin check --locked --target x86_64-pc-windows-msvc`.
- [x] Ajouter le workflow manuel de vérification des plateformes.
- [x] Connecter GitHub CLI et vérifier les droits d'écriture (`fgrx`, ADMIN).
- [x] Générer la paire de signature et versionner la clé publique `DC95D1F87D0F0E72`.
- [ ] Transférer la copie chiffrée de Téléchargements sur un support hors du Mac.
- [x] Confirmer Windows MSVC et Ubuntu x64 sur [GitHub Actions](https://github.com/fgrx/tandaslibre/actions/runs/50120218774).
- [x] Confirmer les deux cibles macOS sur GitHub Actions.

### Initialisation sur le Mac de publication

Depuis la racine du dépôt, dans un terminal interactif :

```sh
sh scripts/setup-release.sh
```

Le script ouvre la connexion GitHub dans le navigateur si nécessaire et affiche les
droits attendus (`WRITE`, `MAINTAIN` ou `ADMIN`). Choisir un mot de passe pour
Minisign 2. La clé Ed25519 chiffrée `~/.minisign/tandaslibre.key` reste locale ;
en conserver une sauvegarde indépendante et garder le mot de passe dans un
gestionnaire. Ajouter uniquement `releases/tandaslibre.pub` à Git. Le script
refuse de remplacer une clé. Ne pas renouveler la paire sans prévoir la
transition des applications déjà installées.

Une fois le workflow présent sur `main`, lancer depuis GitHub Actions
« Vérification des plateformes » ou `gh workflow run check-platforms.yml`.
Ces contrôles Rust ne remplacent pas les essais des installateurs.

### Préparer une version localement

Rust stable et Python 3.9+ requis. Si Cargo est introuvable, charger
`source "$HOME/.cargo/env"`. `python3 scripts/release.py status` lit la version
locale, sans interroger les publications distantes.

Après validation du texte, créer `releases/0.2.0-beta.1.json` sur ce modèle
(exemple fictif, remplacer les trois listes) :

```json
{
  "fr": ["Correction de la lecture."],
  "en": ["Fixed playback."],
  "es": ["Se ha corregido la reproducción."]
}
```

```sh
python3 scripts/release.py notes 0.2.0-beta.1
cargo fetch --locked
python3 scripts/release.py prepare 0.2.0-beta.1
git diff -- Cargo.toml Cargo.lock
```

`prepare` exige une progression stricte (`X.Y.Z-beta.1`, `X.Y.Z-beta.2`,
`X.Y.Z`), actualise les fichiers Cargo et restaure leur contenu en cas d'échec
des vérifications. Aucune action Git distante. `notes` sans argument affiche
les notes de la version courante. Les fichiers JSON constituent l'historique
traduit pour l'application et le futur site ; anglais par défaut.

## 2. Installateurs et distribution — en cours

Workflow : [Installateurs](https://github.com/fgrx/tandaslibre/actions/workflows/installers.yml).
Le [premier essai technique](https://github.com/fgrx/tandaslibre/actions/runs/50122043038)
porte sur `0.1.0`, sans publication. Les artefacts de CI sont accessibles aux
utilisateurs connectés pendant 14 jours, y compris avant publication sur ce dépôt public.

### Procédure pour une version avec notes

1. Après confirmation des notes, vérifier les modifications, committer les
   fichiers de la version et pousser `main`. Depuis ce commit, lancer
   `gh workflow run installers.yml --ref main`. Conserver le numéro du run.
2. Ouvrir le résultat avec `gh run view NUMERO`. Une fois les quatre tâches
   réussies, lancer `python3 scripts/distribute.py draft NUMERO` dans le
   Terminal du Mac de publication. Entrer le mot de passe Minisign localement.
   Le script vérifie le dépôt et le commit, récupère les cinq installateurs
   et les deux ZIP Mac, signe `manifest.json` et crée un brouillon GitHub.
   La clé privée ne passe jamais dans GitHub Actions.
3. Tester le contenu de `dist/run-NUMERO/` sur les plateformes concernées.
   Pour Linux, l'AppImage embarque le lanceur et le binaire ; les bibliothèques
   système audio et d'affichage restent nécessaires. Le DEB déclare ses dépendances.
4. Seulement après accord, sur le même commit, exécuter
   `python3 scripts/distribute.py publish`. La commande télécharge le brouillon
   dans un dossier temporaire et vérifie à nouveau les notes, la signature et
   chaque SHA-256. Saisir le tag demandé pour publier sans recompilation.
   En cas de divergence, abandonner le brouillon et refaire les essais.

- [x] Construire les cinq installateurs et les deux ZIP sur les machines standard
  de GitHub Actions depuis `2c5a454` (run `50122043038`, sept fichiers récupérés).
- [ ] Vérifier les dépendances natives, licences, icônes
  et ressources du catalogue dans chaque paquet.
- [x] macOS Apple Silicon et Intel : deux DMG, conserver les noms
  `Tandas-Libre-<version>-macos-<arm64|x86_64>.dmg` attendus par les clients.
  Essais locaux sur `2c5a454` réussis pour Apple Silicon et Intel : signatures
  des applications, DMG et ZIP vérifiés. L’exécution sur un Mac Intel reste à tester.
- [x] Windows x64 : assistant EXE et installation silencieuse vérifiés sur
  Windows Server 2025. Tests utilisateurs sur Windows 10/11 à prévoir. Windows ARM différé.
- [x] Linux x64 : AppImage et DEB construits et extraits sous Ubuntu 22.04.
  Pas de Linux ARM ni de RPM.
- [x] Préparer un manifeste avec type, version,
  canal, cible, taille et empreinte de chaque fichier. Signer le manifeste
  localement avec Minisign, vérifier la signature et les empreintes des fichiers
  (essai avec clé éphémère et rejet d'un fichier altéré).
- [ ] Créer un brouillon GitHub Releases avec notes, tag `v<version>` et tous
  les fichiers. Bloquer la publication si une cible échoue. Fournir les liens de test.
- [ ] Après accord explicite, vérifier le commit et les empreintes et publier
  exactement les fichiers testés. Seule une stable devient « latest » ;
  les bêta sont des préversions. Conserver les anciennes versions.

## 3. Mise à jour de l'application — validation en cours

- [x] Étendre `src/ui/updates.rs` aux trois systèmes : contrôle non bloquant
  au lancement, toutes les 24 h et sur demande. Fonctionner hors connexion.
- [x] Stable par défaut ; option bêta incluant les stables plus récentes.
  Afficher les notes traduites, proposer de reporter, ignorer ou installer.
- [x] Télécharger en arrière-plan avec progression et annulation. Vérifier la
  signature avec la clé embarquée, la cible, la version et l'empreinte avant installation.
- [x] Masquer l’alerte et bloquer l’installation pendant une diffusion, y compris
  si elle démarre pendant la sauvegarde. Attendre la sortie normale du processus.
- [ ] Tester sur chaque système les scripts `src/update/install.*` : installer et
  relancer avec récupération en cas d'échec. Prévoir les autorisations DEB et
  une procédure assistée si macOS ou Windows bloque l'installation sans certificat.
- [x] Partager la bibliothèque entre stable et bêta ; sauvegarder la bibliothèque
  par défaut avant migration au changement de version et refuser un format
  plus récent. Incrémenter `LIBRARY_FORMAT` lors d'une rupture de compatibilité.
- [ ] Vérifier le cycle complet entre deux versions signées (phase 6). L'essai
  `0.1.0` de phase 2 est antérieur à cet outil et n’intègre pas ces changements.

## 4. Catalogue indépendant — validation en cours

- [x] Partir de `src/catalog/builtin_tracks.rs` (révision 11). Définir une
  version de catalogue indépendante, la compatibilité minimale de l'application
  et un paquet de données signé, sans exécutable ni base personnelle.
- [x] Préparer une publication séparée sans changer la dernière version de l'application.
  Afficher les deux versions et permettre la mise à jour sans réinstallation.
- [x] Fusionner ajouts et corrections, orchestres, photos et crédits. Priorité
  aux modifications locales. Conserver morceaux personnels, chemins, notes,
  couleurs, historique, tandas, playlists, préférences audio et fichiers restaurés.
- [x] Sauvegarde SQLite cohérente, migration transactionnelle, tests sur copie :
  mises à jour successives, double application et annulation sur erreur.
- [ ] Valider un téléchargement signé réel et la restauration manuelle (phase 6).

### Publication d’un catalogue

Utiliser un numéro `AAAA.M.N` croissant, par exemple `2026.12.1`. Garder les
identifiants négatifs historiques de `builtin_tracks` : ne jamais les réattribuer.
Les données sont extraites du catalogue embarqué, pas de la base utilisateur.
Le paquet contient les métadonnées publiques, les portraits et les crédits.
Les titres omis ne sont pas supprimés des bibliothèques existantes.

1. Prévisualiser avec `python3 scripts/catalogue.py export 2026.12.1` dans `dist/`.
   Le répertoire est local ; la commande refuse d’écraser un export existant.
2. Créer `releases/catalogue-2026.12.1.json` avec les listes `fr`, `en`, `es`
   du modèle de la phase 1. Vérifier, committer et pousser les sources et les notes.
3. Depuis ce commit propre, `python3 scripts/catalogue.py draft 2026.12.1`
   génère et signe le JSON, vérifie la signature et crée un brouillon GitHub.
   `--minimum 0.2.0-beta.1` est la valeur par défaut. L’augmenter si le format
   ou les données nécessitent un client plus récent.
4. Après les essais et l’accord explicite, `python3 scripts/catalogue.py publish 2026.12.1`
   vérifie la signature et compare le brouillon à un nouvel export local. Saisir
   `catalogue-v2026.12.1` pour confirmer. GitHub marque ces données comme
   préversion pour préserver la dernière application stable ; le catalogue est
   détecté sur les deux canaux indépendamment des bêta du logiciel.

## 5. Assistant OpenCode

- [ ] `/publier`, `/publier-beta` : analyser les changements depuis la dernière
  publication et le travail local, proposer version et synthèse française,
  recueillir les corrections, traduire en anglais et espagnol.
- [ ] Afficher le récapitulatif et les fichiers à inclure. Après accord, préparer
  les notes et la version, tester, effectuer commit et push puis lancer les builds.
- [ ] `/statut-publication`, `/annuler-publication` et `/valider-publication` :
  reprendre un brouillon, l'abandonner ou le publier après les essais manuels.
- [ ] `/publier-catalogue` : même cycle de validation pour les données seules.
  Accepter aussi les demandes en langage naturel.

## 6. Essais de bout en bout

- [ ] Tester les installations propres de `0.2.0-beta.1` avant publication.
- [ ] Tester la mise à jour vers `0.2.0-beta.2`, puis le passage à la stable.
- [ ] Vérifier le refus des paquets altérés, le mode hors ligne, la diffusion,
  les sauvegardes et une actualisation indépendante du catalogue.

## 7. Site — chantier séparé

- [ ] Créer `fgrx/tandaslibre-website` public, Astro et GitHub Pages ;
  concevoir ensemble l'identité visuelle. Confirmer l'achat et les DNS de
  `tandaslibre.com`, activer HTTPS. Budget récurrent visé : 0 € hors domaine.
- [ ] FR/EN/ES, anglais par défaut. Accueil, fonctionnalités, téléchargements,
  nouveautés, documentation, FAQ, Ko-fi, projet, licence et crédits.
- [ ] Synchroniser automatiquement les publications GitHub validées, afficher
  la stable en priorité, les bêta à part et l'historique localisé. Suggérer le
  système détecté tout en proposant les cinq fichiers hébergés par GitHub.
