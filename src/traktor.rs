use crate::{
    audio::TrackTags,
    i18n::Language,
    playlist_import::{self, Import, TrackReference},
};
use anyhow::{bail, Context, Result};
use roxmltree::{Document, Node};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub(crate) struct Source {
    directory: PathBuf,
    collection: HashMap<String, TrackTags>,
    pub playlists: Vec<Playlist>,
}

pub(crate) struct Playlist {
    pub label: String,
    name: String,
    folders: Vec<String>,
    keys: Vec<Option<String>>,
}

impl Source {
    pub(crate) fn open(path: &Path, lang: Language) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let context = || path.display().to_string();
        let text = fs::read_to_string(&path).with_context(context)?;
        let document =
            Document::parse(text.trim_start_matches('\u{feff}')).with_context(context)?;
        let root = document.root_element();
        if !root.has_tag_name("NML") {
            bail!(
                "{}",
                lang.tr(
                    "This file is not a Traktor NML file.",
                    "Ce fichier n’est pas un fichier NML de Traktor.",
                    "Este archivo no es un archivo NML de Traktor.",
                )
            );
        }
        let mut collection = HashMap::new();
        let mut keys = Vec::new();
        let lists = child(root, "PLAYLISTS");
        if let Some(tracks) = child(root, "COLLECTION") {
            for entry in tracks.children().filter(|node| node.has_tag_name("ENTRY")) {
                let key = child(entry, "LOCATION").and_then(location_key);
                if lists.is_none() {
                    keys.push(key.clone());
                }
                if let Some(key) = key {
                    let info = child(entry, "INFO");
                    collection.insert(
                        key,
                        TrackTags {
                            title: attr(entry, "TITLE").map(str::to_owned),
                            artist: attr(entry, "ARTIST").map(str::to_owned),
                            genre: info.and_then(|node| attr(node, "GENRE")).map(str::to_owned),
                            ..Default::default()
                        },
                    );
                }
            }
        }

        let mut playlists = Vec::new();
        if let Some(lists) = lists {
            playlists.extend(lists.descendants().filter_map(read_playlist));
        } else if !keys.is_empty() {
            // Some NML exports contain only collection entries, in playlist order.
            let name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            playlists.push(Playlist {
                label: name.clone(),
                name,
                folders: Vec::new(),
                keys,
            });
        }
        Ok(Self {
            directory: path.parent().unwrap_or(Path::new(".")).to_owned(),
            collection,
            playlists,
        })
    }

    pub(crate) fn read(&self, selected: &[usize]) -> Vec<Import> {
        selected
            .iter()
            .map(|&index| {
                let playlist = &self.playlists[index];
                let tracks: Vec<_> = playlist
                    .keys
                    .iter()
                    .filter_map(|key| {
                        let key = key.as_deref()?;
                        Some(TrackReference {
                            file: track_file(&self.directory, key)?,
                            tags: self.collection.get(key).cloned().unwrap_or_default(),
                            mixxx: None,
                        })
                    })
                    .collect();
                Import {
                    name: playlist.name.clone(),
                    folders: playlist.folders.clone(),
                    skipped: playlist.keys.len() - tracks.len(),
                    tracks,
                }
            })
            .collect()
    }
}

fn read_playlist(node: Node<'_, '_>) -> Option<Playlist> {
    if !node.has_tag_name("NODE") || node.attribute("TYPE") != Some("PLAYLIST") {
        return None;
    }
    let name = attr(node, "NAME")?;
    let list = child(node, "PLAYLIST")?;
    let mut folders: Vec<_> = node
        .ancestors()
        .skip(1)
        .filter(|parent| parent.has_tag_name("NODE") && parent.attribute("TYPE") == Some("FOLDER"))
        .filter_map(|parent| attr(parent, "NAME").filter(|name| *name != "$ROOT"))
        .collect();
    folders.reverse();
    let keys = list
        .children()
        .filter(|node| node.has_tag_name("ENTRY"))
        .map(|entry| {
            let key = child(entry, "PRIMARYKEY")?;
            if !matches!(key.attribute("TYPE"), None | Some("TRACK" | "STEM")) {
                return None;
            }
            key.attribute("KEY")
                .filter(|key| !key.is_empty())
                .map(str::to_owned)
        })
        .collect();
    Some(Playlist {
        label: folders
            .iter()
            .copied()
            .chain([name])
            .collect::<Vec<_>>()
            .join(" / "),
        name: name.to_owned(),
        folders: folders.into_iter().map(str::to_owned).collect(),
        keys,
    })
}

fn location_key(location: Node<'_, '_>) -> Option<String> {
    let volume = location.attribute("VOLUME").unwrap_or("");
    let directory = location
        .attribute("DIR")
        .filter(|dir| !dir.is_empty())
        .unwrap_or("/:");
    let file = location.attribute("FILE").filter(|file| !file.is_empty())?;
    Some(format!("{volume}{directory}{file}"))
}

fn track_file(directory: &Path, key: &str) -> Option<String> {
    // NML uses `/:` between the volume, each directory and the filename.
    let Some((volume, relative)) = key.split_once("/:") else {
        return playlist_import::local_entry(directory, key);
    };
    if relative.is_empty() || relative.ends_with("/:") {
        return None;
    }
    let relative = relative.replace("/:", "/");
    if volume.is_empty() && !relative.contains(['/', '\\']) {
        return playlist_import::local_entry(directory, &relative);
    }
    let windows_drive = volume.as_bytes().get(1) == Some(&b':')
        && volume.len() == 2
        && volume.as_bytes()[0].is_ascii_alphabetic();
    if windows_drive || volume.starts_with(r"\\") {
        return playlist_import::local_entry(directory, &format!("{volume}/{relative}"));
    }
    if volume.contains(['/', '\\']) || matches!(volume, "." | "..") {
        return None;
    }
    let mount = Path::new("/Volumes").join(volume);
    let root = if volume.is_empty() || (volume == "Macintosh HD" && !mount.is_dir()) {
        Path::new("/")
    } else {
        &mount
    };
    playlist_import::local_file(&root.join(relative))
}

fn child<'a, 'input>(node: Node<'a, 'input>, tag: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|node| node.has_tag_name(tag))
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute(name)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}
