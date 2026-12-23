# Discographies classiques en cours de vérification

## Préparation de la base d’intégration

Depuis la racine, avec les TSV fournis et la base livrée :

```sh
python3 scripts/review-classics.py
python3 scripts/prepare-classics.py target/classics/preview.sqlite
```

Le chemin de sortie doit être neuf. `tandalibredb.sqlite` est lu en lecture seule.
La copie est reconstruite en remplaçant uniquement les pistes classiques de
cette édition. `import-plan.tsv` indique pour chaque ligne de `catalog.tsv` le motif de mise
en attente ou l’identifiant attribué dans la copie (`ready`). Ce dernier vaut
`-2000000 - csv_row` **pour cette édition figée uniquement**. Ne pas réutiliser
ces identifiants avec une autre édition sans rapprochement par `recording_id`.

Une fiche complète sans conflit connu peut être retenue avec une seule source.
Les prises à matrices distinctes restent séparées. Les conflits de voix, les
matrices contestées, les crédits abrégés et les rapprochements ambigus non
résolus sont en attente. Le genre original reste dans `genre` même lorsque
`musical_type_id` correspond à `Other`. La copie est destinée aux vérifications
avant livraison : elle ne migre pas les anciens catalogues installés.

## Catalogue et rapprochement

`catalog.tsv` conserve une ligne par fiche de la compilation de Sean Ericson
(2026), [Tango Discographies](https://github.com/sericson0/tango-discographies/tree/7836b7727144c28f60b1a4659dac1e8dcd44c1c8),
sous [licence MIT](LICENSE-Tango-Discographies.txt). Conserver la notice lors de
la redistribution. La compilation ne documente pas toutes les sources initiales
par champ. Les images ne sont pas utilisées. `csv_row` désigne le numéro
d’enregistrement CSV (en-tête = 1), `recording_id` l’identifiant fourni.
Le crédit vocal original reste dans `credit`. Une mention de chant sans nom
est marquée `unnamed`. Les dates avec barres sont au format mois/jour/année.
La formation Francini-Pontier est distinguée de celle d’Enrique Francini.

Après la collecte MusicBrainz, lancer depuis la racine :

```sh
curl -fsS https://raw.githubusercontent.com/sericson0/tango-discographies/7836b7727144c28f60b1a4659dac1e8dcd44c1c8/discographies.csv -o target/classics/discographies.csv
python3 scripts/collect-classics.py target/classics --compare --output discography/classics
```

Le script contrôle l’empreinte SHA-256 du CSV. Le rapprochement exige le même
orchestre, un titre normalisé identique et une date précise au jour. Les liens
MusicBrainz restent des hypothèses : plusieurs prises peuvent partager la date.
`agreement` signifie concordance sur le type et les voix ; `partial` indique
une information incomplète ; `possible_abbreviation` signale un nom abrégé ;
`voice_conflict` et `type_conflict` signalent une divergence ; `ambiguous`
indique plusieurs fiches de même clé dans au moins une source. `unmatched`
ne signifie pas que l’enregistrement est absent de MusicBrainz.

`catalog-coverage.tsv` compte les lignes de cette compilation, pas les prises
uniques. `complete` exige un titre, une date au moins à l’année, un genre et
un chanteur ou une mention instrumentale. `full_date` compte parmi celles-ci
les fiches datées au jour. Les genres hors tango, vals et milonga sont conservés.
Les fiches propres à MusicBrainz restent dans `recordings.tsv`.

## Revue des prises

Lancer `python3 scripts/review-classics.py` après le rapprochement, sur les
exports complets. La commande régénère trois fichiers, sans modifier SQLite :

- `agreements.tsv` : les deux sources concordent sur les quatre champs. Une
  concordance ne garantit pas que les deux sources sont indépendantes.
- `review.tsv` : chaque ligne litigieuse reste identifiable par `csv_row`.
  Les matrices distinctes, les différences de crédits et les fiches MusicBrainz
  multiples sont signalées séparément. `other_matrix_rows` renvoie aux autres
  lignes portant la même matrice pour ce titre, cet orchestre et ce label.
  `confirmed_alias` documente le pseudonyme Guillermo Coral de Guillermo Rico
  chez Canaro. `suggest_singer` propose un crédit absent de la compilation.
- `extra-review.tsv` : candidats MusicBrainz complets sans correspondance exacte.
  `csv_rows` et `catalog_versions` permettent de comparer les dates partielles,
  variantes de titre et autres versions sans les fusionner.

Pour Adolfo Berón, la [parution MusicBrainz](https://musicbrainz.org/release/79e8c047-e0f0-4836-aa4f-a8570e943b7e)
ne documente pas de date de prise. Le titre *La guitarra del tango* ne suffit
pas à établir le genre ou l’absence de chant de chaque piste.

## Collecte MusicBrainz

Source : [données principales de MusicBrainz](https://musicbrainz.org/doc/MusicBrainz_Database)
([CC0](https://musicbrainz.org/doc/About/Data_License)). Les genres communautaires,
les annotations et les notes des utilisateurs ne sont pas utilisés.

Depuis la racine du dépôt, avec Python 3.9 ou plus récent :

```sh
python3 scripts/collect-classics.py target/classics --output discography/classics
```

Le script lit `tandalibredb.sqlite` en lecture seule et exclut les noms de
`MODERN_ORCHESTRAS` dans `src/reference_data.rs`. Les identifiants des artistes
sont dans `artists.tsv`. Pour ajouter un orchestre classique, vérifier
son identité sur MusicBrainz et renseigner son nom exact et son identifiant.
Seuls les enregistrements audio où cet artiste est crédité en premier sont
retenus. Les fiches distinctes de ses formations ou les collaborations sous
un autre nom peuvent donc manquer.

Les pages JSON sont mises en cache dans `target/classics`. Relancer la commande
reprend la collecte. Ajouter `--offline` pour exploiter uniquement les pages
déjà reçues. Utiliser un répertoire de cache neuf pour une actualisation complète.

- `coverage.tsv` : avancement par orchestre. `pending` signifie que la collecte
  n’a pas commencé. Le rapport pages reçues / total compte les fiches de l’API
  avant filtrage, pas la couverture de la discographie réelle.
- `recordings.tsv` : une ligne par identifiant MusicBrainz et orchestre.
  `source` renvoie à la fiche. `works` contient les identifiants des œuvres.
  La date provient de la relation d’interprétation, jamais de la sortie du disque.
  Une plage de dates ou des dates contradictoires laissent le champ vide.
- `candidates.tsv` : fiches avec date, type de l’œuvre et voix documentés.
  `work_type` est une indication tirée du commentaire de désambiguïsation de
  l’œuvre ; vérifier que l’arrangement enregistré correspond à ce type.
  `same_title_date` compte les fiches de même orchestre, titre normalisé et date.
  Au-delà de 1, comparer les prises, matrices et éditions avant tout import.

Les chanteurs viennent des relations vocales explicites. Les autres artistes
crédités ne sont pas assimilés à des chanteurs. `instrumental` exige une mention
explicite sur l’interprétation ; `unknown` signale un crédit manquant et
`conflict` des mentions incompatibles. Les TSV sont des documents de travail
indépendants de l’import des pistes intégrées.
