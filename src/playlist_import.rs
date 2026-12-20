use crate::{audio, catalog, i18n::Language, library::UNKNOWN_ORCHESTRA};
use encoding_rs::{Encoding, WINDOWS_1252};
use roxmltree::{Document, Node};
use std::{
    collections::{BTreeMap, HashMap},
    error::Error,
    fs,
    path::{Path, PathBuf},
};
use url::Url;
use walkdir::WalkDir;

mod foobar;

pub(crate) const EXTENSIONS: &[&str] = &["m3u", "m3u8", "pls", "xspf", "wpl", "fpl", "fplite"];
const XSPF: &str = "http://xspf.org/ns/0/";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

pub(crate) struct Import {
    pub name: String,
    pub folders: Vec<String>,
    pub tracks: Vec<TrackReference>,
    pub skipped: usize,
}

pub(crate) struct TrackReference {
    pub file: String,
    pub tags: audio::TrackTags,
    pub mixxx: Option<MixxxMetadata>,
}

pub(crate) struct MixxxMetadata {
    pub bpm: Option<f64>,
    pub rating: Option<u8>,
    pub is_cortina: bool,
    pub play_count: i64,
    pub added_at: Option<String>,
    pub last_played_at: Option<String>,
}

pub(crate) struct PastSet {
    pub name: String,
    pub tracks: Vec<PastTrack>,
}

pub(crate) struct PastTrack {
    pub title: String,
    pub artist: Option<String>,
    pub orchestra_id: Option<i64>,
    pub unsplit_title: Option<String>,
}

#[derive(Default)]
struct Reference {
    file: Option<String>,
    label: Option<String>,
    display: Option<String>,
    title: Option<String>,
    artist: Option<String>,
}

impl Reference {
    fn local(directory: &Path, value: &str, label: Option<&str>) -> Self {
        Self {
            file: local_entry(directory, value),
            label: reference_stem(value),
            display: label.and_then(nonempty).map(str::to_owned),
            ..Self::default()
        }
    }

    fn read_virtual_dj_metadata(&mut self, metadata: &str) {
        // VirtualDJ writes a fragment with one element per field.
        let xml = format!("<track>{metadata}</track>");
        if let Ok(document) = Document::parse(&xml) {
            let root = document.root_element();
            let tag = |name| {
                let node = child(root, name)?;
                nonempty(node.text()?).map(str::to_owned)
            };
            self.title = tag("title");
            self.artist = tag("artist");
        }
    }
}

struct Parsed {
    name: String,
    entries: Vec<Reference>,
}

pub(crate) fn read(path: &Path, lang: Language) -> Result<Import, Box<dyn Error>> {
    let import = parse(path, lang)?.into_import();
    if import.tracks.is_empty() {
        return Err(lang
            .tr(
                "This playlist contains no supported local audio references.",
                "Cette playlist ne contient aucune référence à un fichier audio local pris en charge.",
                "Esta lista no contiene referencias a archivos de audio locales compatibles.",
            )
            .into());
    }
    Ok(import)
}

impl Parsed {
    fn into_import(self) -> Import {
        let Self { name, entries } = self;
        let count = entries.len();
        let tracks: Vec<_> = entries
            .into_iter()
            .filter_map(|entry| {
                let file = entry.file?;
                let (artist, title) = display_parts(entry.display.as_deref());
                Some(TrackReference {
                    file,
                    tags: audio::TrackTags {
                        title: entry.title.or_else(|| title.map(str::to_owned)),
                        artist: entry.artist.or_else(|| artist.map(str::to_owned)),
                        ..Default::default()
                    },
                    mixxx: None,
                })
            })
            .collect();
        let skipped = count - tracks.len();
        Import {
            name,
            folders: Vec::new(),
            tracks,
            skipped,
        }
    }
}

#[derive(Clone)]
pub(crate) struct VirtualDjPlaylist {
    path: PathBuf,
    folders: Vec<String>,
    pub label: String,
}

impl VirtualDjPlaylist {
    pub(crate) fn read(self, lang: Language) -> anyhow::Result<Import> {
        let mut import = parse(&self.path, lang)
            .map(Parsed::into_import)
            .map_err(|error| anyhow::anyhow!("{}: {error}", self.path.display()))?;
        import.folders = self.folders;
        Ok(import)
    }
}

pub(crate) fn list_virtual_dj(directory: &Path) -> anyhow::Result<Vec<VirtualDjPlaylist>> {
    let mut roots: Vec<_> = ["MyLists", "My Lists", "Playlists"]
        .map(|name| directory.join(name))
        .into_iter()
        .filter(|path| path.is_dir())
        .collect();
    let is_virtual_dj_home = directory
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("VirtualDJ"));
    if roots.is_empty() && !is_virtual_dj_home {
        roots.push(directory.to_owned());
    }
    let multiple_sources = roots.len() > 1;
    let mut playlists = Vec::new();
    for root in roots {
        let source = root
            .file_name()
            .filter(|_| multiple_sources)
            .map(|name| name.to_string_lossy());
        for entry in WalkDir::new(&root).min_depth(1).sort_by_file_name() {
            let entry = entry?;
            if !entry.file_type().is_file() {
                continue;
            }
            let extension = entry.path().extension().and_then(|ext| ext.to_str());
            if !extension.is_some_and(|ext| {
                ["vdjfolder", "m3u", "m3u8"]
                    .iter()
                    .any(|kind| ext.eq_ignore_ascii_case(kind))
            }) {
                continue;
            }
            let relative = entry.path().strip_prefix(&root)?;
            let folders: Vec<_> = relative
                .parent()
                .unwrap_or(Path::new(""))
                .components()
                .map(|component| {
                    let name = component.as_os_str().to_string_lossy();
                    name.strip_suffix(".subfolders").unwrap_or(&name).to_owned()
                })
                .collect();
            let name = relative.file_stem().unwrap_or_default().to_string_lossy();
            let label = source
                .as_deref()
                .into_iter()
                .chain(folders.iter().map(String::as_str))
                .chain(std::iter::once(name.as_ref()))
                .collect::<Vec<_>>()
                .join(" / ");
            playlists.push(VirtualDjPlaylist {
                path: entry.into_path(),
                folders,
                label,
            });
        }
    }
    Ok(playlists)
}

#[derive(Default)]
pub(crate) struct PastOrchestras {
    names: HashMap<String, Option<i64>>,
    surnames: HashMap<String, Option<i64>>,
}

impl PastOrchestras {
    pub fn new<'a>(names: impl IntoIterator<Item = (i64, &'a str)>) -> Self {
        let mut orchestras = Self::default();
        for (id, name) in names {
            let key = catalog::key(name);
            if key.is_empty() || name.trim().eq_ignore_ascii_case(UNKNOWN_ORCHESTRA) {
                continue;
            }
            Self::add(&mut orchestras.names, key, id);
            if let Some((first, rest)) = name.trim().split_once(char::is_whitespace) {
                let surname = catalog::key(rest);
                if surname.chars().count() >= 4 {
                    Self::add(&mut orchestras.surnames, surname.clone(), id);
                    Self::add(
                        &mut orchestras.names,
                        format!("{surname}{}", catalog::key(first)),
                        id,
                    );
                }
            }
        }
        orchestras
    }

    fn add(index: &mut HashMap<String, Option<i64>>, key: String, id: i64) {
        let entry = index.entry(key).or_insert(Some(id));
        if *entry != Some(id) {
            *entry = None;
        }
    }

    fn lookup(&self, credit: &str) -> Option<i64> {
        let key = catalog::key(credit);
        if let Some(id) = self.names.get(&key) {
            return *id;
        }
        let words: Vec<_> = credit
            .split(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '_'))
            .map(catalog::key)
            .filter(|word| !word.is_empty())
            .skip_while(|word| matches!(word.as_str(), "orquesta" | "tipica"))
            .take_while(|word| !matches!(word.as_str(), "con" | "canta" | "avec" | "feat" | "ft"))
            .collect();
        let key = words.concat();
        if let Some(id) = self.names.get(&key).or_else(|| self.surnames.get(&key)) {
            return *id;
        }
        // A catalog entry may itself use the short form of the orchestra's name.
        let surname = words.get(1..)?.concat();
        self.names.get(&surname).copied().flatten()
    }

    fn split<'a>(&self, label: &'a str) -> Option<(&'a str, &'a str, i64)> {
        let parts = label
            .match_indices(['-', '–', '—', '−', '_'])
            .filter_map(|(offset, separator)| {
                let (left, right) = label.split_at(offset);
                Some((nonempty(left)?, nonempty(&right[separator.len()..])?))
            });
        let prefix = parts
            .clone()
            .find_map(|(left, right)| self.lookup(left).map(|id| (left, right, id)));
        let suffix = parts
            .rev()
            .find_map(|(left, right)| self.lookup(right).map(|id| (right, left, id)));
        match (prefix, suffix) {
            (Some(found), None) | (None, Some(found)) => Some(found),
            _ => None,
        }
    }
}

pub(crate) fn read_past_set(
    path: &Path,
    lang: Language,
    orchestras: &PastOrchestras,
) -> Result<PastSet, Box<dyn Error>> {
    let Parsed { name, entries } = parse(path, lang)?;
    let tracks: Vec<_> = entries
        .into_iter()
        .filter_map(|entry| past_track(entry, orchestras))
        .collect();
    if tracks.is_empty() {
        return Err(lang
            .tr(
                "No track titles could be read from this playlist.",
                "Aucun titre de morceau n’a pu être lu dans cette playlist.",
                "No se pudo leer ningún título de tema de esta lista.",
            )
            .into());
    }
    Ok(PastSet { name, tracks })
}

fn past_track(entry: Reference, orchestras: &PastOrchestras) -> Option<PastTrack> {
    let (title, artist) = (entry.title.as_deref(), entry.artist.as_deref());
    let recognized = |credit: &str| orchestras.lookup(credit).map(|id| (credit.to_owned(), id));
    let display = entry.display.as_deref().map(without_track_number);
    let split_display = display.and_then(|label| orchestras.split(label));
    let playlist_title = title.or(split_display.map(|(_, title, _)| title));
    let playlist_orchestra = artist
        .and_then(recognized)
        .or_else(|| split_display.map(|(credit, _, id)| (credit.to_owned(), id)));
    let tags = entry
        .file
        .as_deref()
        .map(Path::new)
        .filter(|path| {
            (playlist_title.is_none() || playlist_orchestra.is_none())
                && path.is_absolute()
                && path.is_file()
        })
        .map(audio::track_tags)
        .unwrap_or_default();
    let filename = entry.label.as_deref().map(without_track_number);
    let split_file = filename.and_then(|label| orchestras.split(label));
    let orchestra = playlist_orchestra
        .or_else(|| tags.album_artist.as_deref().and_then(recognized))
        .or_else(|| tags.artist.as_deref().and_then(recognized))
        .or_else(|| split_file.map(|(credit, _, id)| (credit.to_owned(), id)));

    let combined = display.or(filename);
    let (fallback_artist, fallback_title) = past_display_parts(combined);
    let extracted = playlist_title
        .or(tags.title.as_deref())
        .or_else(|| {
            // A plain title in a display label is more useful than a bare file name.
            display.filter(|_| fallback_artist.is_none())
        })
        .or(split_file.map(|(_, title, _)| title));
    let title = extracted.or(fallback_title)?;
    let unsplit_title = combined
        .filter(|_| extracted.is_none() && fallback_artist.is_some())
        .map(str::to_owned);
    let orchestra_id = orchestra.as_ref().map(|(_, id)| *id);
    Some(PastTrack {
        title: title.to_owned(),
        artist: orchestra.map(|(credit, _)| credit).or_else(|| {
            artist
                .or(tags.artist.as_deref())
                .or(fallback_artist)
                .map(str::to_owned)
        }),
        orchestra_id,
        unsplit_title,
    })
}

fn past_display_parts(label: Option<&str>) -> (Option<&str>, Option<&str>) {
    let parts = label.and_then(|label| {
        [" - ", " – ", " — ", " − "]
            .into_iter()
            .filter_map(|separator| label.split_once(separator))
            .min_by_key(|(prefix, _)| prefix.len())
    });
    match parts {
        Some((_, suffix)) if catalog::key(suffix) == "instrumental" => (None, label),
        Some((credit, title)) => (nonempty(credit), nonempty(title)),
        None => (None, label),
    }
}

pub(crate) fn without_track_number(title: &str) -> &str {
    let title = title.trim_start();
    let digits = title.bytes().take_while(u8::is_ascii_digit).count();
    let separators = ['.', '-', '_', '–', '—', '−'];
    let rest = title[digits..].trim_start();
    if (1..=3).contains(&digits) && rest.starts_with(separators) {
        return nonempty(rest.trim_start_matches(separators)).unwrap_or(title);
    }
    title
}

fn parse(path: &Path, lang: Language) -> Result<Parsed, Box<dyn Error>> {
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    let extension = extension.to_ascii_lowercase();
    if !EXTENSIONS.contains(&extension.as_str()) && extension != "vdjfolder" {
        return Err(lang
            .tr(
                "Supported playlist formats: M3U, M3U8, PLS, XSPF, WPL, FPL and FPLITE.",
                "Formats de playlist pris en charge : M3U, M3U8, PLS, XSPF, WPL, FPL et FPLITE.",
                "Formatos de lista compatibles: M3U, M3U8, PLS, XSPF, WPL, FPL y FPLITE.",
            )
            .into());
    }
    let path = std::path::absolute(path)?;
    let directory = path.parent().unwrap_or(Path::new("."));
    let data = fs::read(&path)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut playlist = Parsed {
        name: name.trim().to_owned(),
        entries: Vec::new(),
    };
    if playlist.name.is_empty() {
        playlist.name = lang
            .tr("Imported playlist", "Playlist importée", "Lista importada")
            .into();
    }
    if extension == "fpl" {
        playlist.entries = foobar::binary(directory, &data).ok_or_else(|| {
            lang.tr(
                "Invalid or unsupported FPL file. Try exporting as M3U8 from foobar2000.",
                "Fichier FPL invalide ou incompatible. Essayez un export M3U8 depuis foobar2000.",
                "Archivo FPL no válido o incompatible. Prueba a exportar en M3U8 desde foobar2000.",
            )
        })?;
        return Ok(playlist);
    }
    let text = if let Some((encoding, bom)) = Encoding::for_bom(&data) {
        encoding.decode_without_bom_handling_and_without_replacement(&data[bom..])
    } else if matches!(extension.as_str(), "m3u" | "pls") {
        Some(std::str::from_utf8(&data).map_or_else(
            |_| WINDOWS_1252.decode_without_bom_handling(&data).0,
            Into::into,
        ))
    } else {
        std::str::from_utf8(&data).ok().map(Into::into)
    }
    .ok_or_else(|| {
        lang.tr(
            "Invalid text encoding in the playlist.",
            "Encodage de texte invalide dans la playlist.",
            "Codificación de texto no válida en la lista.",
        )
    })?;

    let invalid_format = || {
        lang.tr(
            "The file is not a valid playlist in the selected format.",
            "Le fichier n’est pas une playlist valide dans le format sélectionné.",
            "El archivo no es una lista válida en el formato seleccionado.",
        )
    };
    match extension.as_str() {
        "fplite" => {
            playlist.entries = text
                .lines()
                .filter_map(nonempty)
                .map(|line| foobar::reference(directory, line))
                .collect();
        }
        "m3u" | "m3u8" => {
            let mut label = None;
            let mut virtual_dj_metadata = None;
            for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                if line.starts_with("#EXT-X-") {
                    return Err(lang
                        .tr(
                            "HLS streaming playlists cannot be imported.",
                            "Les playlists de streaming HLS ne peuvent pas être importées.",
                            "No se pueden importar listas de streaming HLS.",
                        )
                        .into());
                }
                if let Some(info) = line.strip_prefix("#EXTINF:") {
                    label = info.split_once(',').map(|(_, title)| title);
                } else if let Some(info) = line.strip_prefix("#EXTVDJ:") {
                    virtual_dj_metadata = Some(info);
                } else if let Some(title) = line.strip_prefix("#PLAYLIST:") {
                    set_title(&mut playlist, Some(title));
                } else if !line.starts_with('#') {
                    let mut entry = Reference::local(directory, line, label.take());
                    if let Some(metadata) = virtual_dj_metadata.take() {
                        entry.read_virtual_dj_metadata(metadata);
                    }
                    playlist.entries.push(entry);
                }
            }
        }
        "pls" => {
            let mut lines = text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with([';', '#']));
            if !lines
                .next()
                .is_some_and(|line| line.eq_ignore_ascii_case("[playlist]"))
            {
                return Err(invalid_format().into());
            }
            let mut entries = BTreeMap::new();
            let mut labels = BTreeMap::new();
            for (key, value) in lines.filter_map(|line| line.split_once('=')) {
                let key = key.trim().to_ascii_lowercase();
                if let Some(index) = key
                    .strip_prefix("file")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    entries.insert(index, value.trim());
                } else if let Some(index) = key
                    .strip_prefix("title")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    labels.insert(index, value.trim());
                }
            }
            for (index, entry) in entries {
                playlist
                    .entries
                    .push(Reference::local(directory, entry, labels.remove(&index)));
            }
        }
        "vdjfolder" => {
            let document = Document::parse(&text)?;
            let root = document.root_element();
            if !root.has_tag_name("VirtualFolder") {
                return Err(invalid_format().into());
            }
            let mut songs: Vec<_> = root
                .children()
                .filter(|node| node.has_tag_name("song"))
                .map(|node| {
                    let index = node
                        .attribute("idx")
                        .and_then(|value| value.parse::<usize>().ok());
                    (index, node)
                })
                .collect();
            if songs.iter().all(|(index, _)| index.is_some()) {
                songs.sort_by_key(|(index, _)| *index);
            }
            for (_, song) in songs {
                let mut entry = song.attribute("path").map_or_else(Reference::default, |file| {
                    Reference::local(directory, file, None)
                });
                entry.title = song.attribute("title").and_then(nonempty).map(str::to_owned);
                entry.artist = song.attribute("artist").and_then(nonempty).map(str::to_owned);
                playlist.entries.push(entry);
            }
        }
        "xspf" | "wpl" => {
            let document = Document::parse(&text)?;
            let root = document.root_element();
            if extension == "xspf" && root.has_tag_name((XSPF, "playlist")) {
                let base = Url::from_file_path(&path).map_err(|_| invalid_format())?;
                let list = child(root, (XSPF, "trackList")).ok_or_else(invalid_format)?;
                for track in list
                    .children()
                    .filter(|node| node.has_tag_name((XSPF, "track")))
                {
                    let locations = || {
                        track
                            .children()
                            .filter(|node| node.has_tag_name((XSPF, "location")))
                    };
                    let mut file = None;
                    for path in locations()
                        .filter_map(|location| url_file(&xspf_location(&base, location)?))
                    {
                        if Path::new(&path).is_file() {
                            file = Some(path);
                            break;
                        }
                        file.get_or_insert(path);
                    }
                    let label = locations().find_map(|location| {
                        let url = xspf_location(&base, location)?;
                        reference_stem(url.as_str())
                    });
                    let tag = |name| {
                        let node = child(track, (XSPF, name))?;
                        nonempty(node.text()?).map(str::to_owned)
                    };
                    playlist.entries.push(Reference {
                        file,
                        label,
                        display: None,
                        title: tag("title"),
                        artist: tag("creator"),
                    });
                }
                set_title(
                    &mut playlist,
                    child(root, (XSPF, "title")).and_then(|node| node.text()),
                );
            } else if extension == "wpl" && root.has_tag_name("smil") {
                let body = child(root, "body").ok_or_else(invalid_format)?;
                for media in body.descendants().filter(|node| node.has_tag_name("media")) {
                    let entry = media
                        .attribute("src")
                        .map_or_else(Reference::default, |src| {
                            Reference::local(directory, src, None)
                        });
                    playlist.entries.push(entry);
                }
                let title = child(root, "head")
                    .and_then(|head| child(head, "title"))
                    .and_then(|node| node.text());
                set_title(&mut playlist, title);
            } else {
                return Err(invalid_format().into());
            }
        }
        _ => unreachable!(),
    }
    Ok(playlist)
}

fn child<'a, 'input, 'name>(
    node: Node<'a, 'input>,
    tag: impl Into<roxmltree::ExpandedName<'name, 'name>>,
) -> Option<Node<'a, 'input>> {
    let tag = tag.into();
    node.children().find(|node| node.has_tag_name(tag))
}

fn set_title(playlist: &mut Parsed, title: Option<&str>) {
    if let Some(title) = title.and_then(nonempty) {
        playlist.name = title.to_owned();
    }
}

fn nonempty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn display_parts(value: Option<&str>) -> (Option<&str>, Option<&str>) {
    let value = value.and_then(nonempty);
    if let Some((artist, title)) = value.and_then(|value| value.split_once(" - ")) {
        (nonempty(artist), nonempty(title))
    } else {
        (None, value)
    }
}

fn reference_stem(value: &str) -> Option<String> {
    let local_path;
    let path = if let Ok(url) = Url::parse(value) {
        if url.scheme().len() > 1 {
            local_path = url.to_file_path().ok()?;
            local_path.to_str()?
        } else {
            value // Windows drive letter.
        }
    } else {
        value
    };
    let name = Path::new(path.rsplit(['/', '\\']).next()?);
    if !audio::is_audio(name) {
        return None;
    }
    nonempty(name.file_stem()?.to_str()?).map(str::to_owned)
}

fn xspf_location(base: &Url, location: Node<'_, '_>) -> Option<Url> {
    let bases: Vec<_> = location
        .ancestors()
        .filter_map(|n| n.attribute((XML, "base")))
        .collect();
    let base = bases
        .iter()
        .rev()
        .try_fold(base.clone(), |base, part| base.join(part))
        .ok()?;
    let value = location.text()?.trim();
    base.join(value).ok()
}

pub(crate) fn local_entry(directory: &Path, value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let windows_drive =
        value.as_bytes().get(1) == Some(&b':') && value.as_bytes()[0].is_ascii_alphabetic();
    if !windows_drive {
        if let Ok(url) = Url::parse(value) {
            return url_file(&url);
        }
    }
    if !cfg!(windows) && (windows_drive || value.starts_with(r"\\")) {
        return audio::is_audio(Path::new(value)).then(|| value.to_owned());
    }
    let direct = local_file(&directory.join(value));
    if direct
        .as_deref()
        .is_some_and(|path| Path::new(path).is_file())
        || !value.contains('\\')
    {
        return direct;
    }
    local_file(&directory.join(value.replace('\\', "/"))).or(direct)
}

fn url_file(url: &Url) -> Option<String> {
    if url.scheme() != "file" || url.has_host() {
        return None;
    }
    local_file(&url.to_file_path().ok()?)
}

pub(crate) fn local_file(path: &Path) -> Option<String> {
    if !audio::is_audio(path) {
        return None;
    }
    if path.is_file() {
        if let Ok(canonical) = path.canonicalize() {
            return canonical.into_os_string().into_string().ok();
        }
    }
    path.to_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn past_sets_extract_either_label_order_without_the_audio_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("milonga.m3u8");
        fs::write(
            &path,
            "#EXTM3U\n\
             #EXTINF:20,Orquesta Típica Juan D’Arienzo con Alberto Echagüe — La_cumparsita [1937]\nmissing.mp3\n\
             #EXTINF:20,La cumparsita (1951) – D'Arienzo\nmissing2.mp3\n\
             C:\\Tangos\\03 - Rodolfo-Biagi - Café del barrio.mp3\n\
             9 de julio.mp3\n\
             #EXTINF:20,Orquesta desconocida - El vals\nmissing3.mp3\n\
             #EXTINF:20,de Angelis - Tema ambiguo\nmissing4.mp3\n",
        )
        .unwrap();
        let orchestras = PastOrchestras::new([
            (7, "Juan D'ARIENZO"),
            (2, "Rodolfo Biagi"),
            (10, "Alfredo de Angelis"),
            (11, "Otro de Angelis"),
        ]);
        let set = read_past_set(&path, Language::English, &orchestras).unwrap();
        assert_eq!(
            set.tracks
                .iter()
                .map(|track| (track.title.as_str(), track.orchestra_id))
                .collect::<Vec<_>>(),
            [
                ("La_cumparsita [1937]", Some(7)),
                ("La cumparsita (1951)", Some(7)),
                ("Café del barrio", Some(2)),
                ("9 de julio", None),
                ("El vals", None),
                ("Tema ambiguo", None),
            ]
        );
    }

    #[test]
    fn reads_numbered_entries_xml_locations_and_embedded_titles() {
        let temp = tempfile::tempdir().unwrap();
        let music = temp.path().join("music");
        fs::create_dir(&music).unwrap();
        let first = music.join("Café & vals.flac");
        let second = music.join("Tango.mp3");
        fs::write(&first, []).unwrap();
        fs::write(&second, []).unwrap();
        let uri = Url::from_file_path(&second).unwrap();
        let wpl = "<?wpl version=\"1.0\"?><smil><head><title>Soirée</title></head><body><seq>\
                   <media src=\"music\\Café &amp; vals.flac\"/><media src=\"music\\Tango.mp3\"/>\
                   </seq></body></smil>";
        let utf16 = [0xff, 0xfe]
            .into_iter()
            .chain(wpl.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let cases = [
            (
                "Soirée.PLS",
                b";comment\r\n[playlist]\r\nFile2=music/Tango.mp3\r\n\
                  FILE1=music/Caf\xe9 & vals.flac\r\n"
                    .to_vec(),
            ),
            (
                "tracks.xspf",
                format!(
                    r#"<playlist xmlns="{XSPF}" version="1" xml:base="music/">
                        <title>Soirée</title><trackList>
                            <track><location>https://example.com/live.mp3</location>
                                   <location>Absent.mp3</location>
                                   <location>Caf%C3%A9%20%26%20vals.flac</location></track>
                            <track><location>{uri}</location></track>
                        </trackList></playlist>"#
                )
                .into_bytes(),
            ),
            ("tracks.wpl", utf16),
        ];
        let expected = [first, second].map(|path| {
            path.canonicalize()
                .unwrap()
                .into_os_string()
                .into_string()
                .unwrap()
        });
        for (file, content) in cases {
            let path = temp.path().join(file);
            fs::write(&path, content).unwrap();
            let playlist = read(&path, Language::French).unwrap();
            assert_eq!(playlist.name, "Soirée", "{file}");
            let paths: Vec<_> = playlist.tracks.into_iter().map(|track| track.file).collect();
            assert_eq!(paths, expected, "{file}");
            assert_eq!(playlist.skipped, 0, "{file}");
        }
    }

    #[test]
    fn keeps_missing_local_files_and_skips_unsupported_sources() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("stream.m3u8");
        fs::write(&path, "#EXTM3U\n#EXT-X-VERSION:3\nsegment.aac\n").unwrap();
        assert!(read(&path, Language::English)
            .err()
            .unwrap()
            .to_string()
            .contains("HLS"));
        fs::write(&path, "#EXTM3U\nhttps://example.com/live.mp3\n").unwrap();
        assert!(read(&path, Language::English).is_err());
        fs::write(
            &path,
            "#EXTM3U\nmusic\\missing.mp3\nhttps://example.com/live.mp3\n",
        )
        .unwrap();
        let import = read(&path, Language::English).unwrap();
        assert_eq!(import.tracks.len(), 1);
        assert_eq!(
            Path::new(&import.tracks[0].file),
            temp.path().join("music/missing.mp3")
        );
        assert_eq!(import.skipped, 1);
    }
}
