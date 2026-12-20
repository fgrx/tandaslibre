use super::{nonempty, Path, Reference};

// foobar2000 stores raw paths, including literal '#' and '%' characters.
pub(super) fn reference(directory: &Path, location: &str) -> Reference {
    let path = location
        .strip_prefix("file-relative://")
        .or_else(|| location.strip_prefix("file://"))
        .unwrap_or(location);
    Reference::local(directory, path, None)
}

fn word(data: &mut &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(data.split_off(..4)?.try_into().ok()?) as usize)
}

fn string(pool: &[u8], offset: usize) -> Option<&str> {
    let rest = pool.get(offset..)?;
    let end = rest.iter().position(|&b| b == 0)?;
    std::str::from_utf8(&rest[..end]).ok()
}

// Layout: https://github.com/rr-/fpl_reader/blob/master/fpl-format.md
pub(super) fn binary(directory: &Path, data: &[u8]) -> Option<Vec<Reference>> {
    let mut data =
        data.strip_prefix(b"\xe1\xa0\x9c\x91\xf8\x3c\x77\x42\x85\x2c\x3b\xcc\x14\x01\xd3\xf2")?;
    let size = word(&mut data)?;
    let pool = data.split_off(..size)?;
    let count = word(&mut data)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let flags = word(&mut data)?;
        let path = string(pool, word(&mut data)?)?;
        let subsong = word(&mut data)?;
        let mut entry = reference(directory, path);
        if subsong != 0 {
            // Playing the whole file would be wrong for an individual subsong.
            entry.file = None;
        }
        if flags & 1 != 0 {
            data = data.get(40..)?; // size, timestamp, duration and ReplayGain
            let size = word(&mut data)?.checked_mul(4)?;
            let tags = data.split_off(..size)?;
            read_tags(&mut entry, pool, tags)?;
            if flags & 4 != 0 {
                data = data.get(64..)?;
            }
        }
        entries.push(entry);
    }
    Some(entries)
}

fn read_tags(entry: &mut Reference, pool: &[u8], mut tags: &[u8]) -> Option<()> {
    let count = word(&mut tags)?;
    tags = tags.get(8..)?; // secondary tag count and offset
    let mut keys = tags.split_off(..count.checked_mul(8)?)?;
    let value_count = word(&mut tags)?;
    let values = tags.get(..value_count.checked_mul(4)?)?;
    for _ in 0..count {
        // Multi-valued fields occupy several slots. Keep the first value.
        let index = word(&mut keys)?;
        let key = string(pool, word(&mut keys)?)?;
        let field = if key.eq_ignore_ascii_case("title") {
            &mut entry.title
        } else if key.eq_ignore_ascii_case("artist") {
            &mut entry.artist
        } else {
            continue;
        };
        let mut value = values.get(index.checked_mul(4)?..)?;
        *field = nonempty(string(pool, word(&mut value)?)?).map(str::to_owned);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist_import::{read, read_past_set, Language, PastOrchestras};

    fn sample() -> Vec<u8> {
        let mut data = b"\xe1\xa0\x9c\x91\xf8\x3c\x77\x42\x85\x2c\x3b\xcc\x14\x01\xd3\xf2".to_vec();
        let mut pool = Vec::new();
        let mut add = |value: &str| {
            let offset = pool.len() as u32;
            pool.extend_from_slice(value.as_bytes());
            pool.push(0);
            offset
        };
        let other = add("file-relative://Dos.mp3");
        let first = add(r"file://D:\Música\#1.flac");
        let artist = add("artist");
        let title = add("TITLE");
        let name = add("Pugliese");
        let song = add("La yumba");
        data.extend((pool.len() as u32).to_le_bytes());
        data.extend(pool);
        data.extend([4, 5, first, 0].into_iter().flat_map(u32::to_le_bytes));
        data.extend([0; 40]);
        let tags = [11, 2, 0, 8, 0, artist, 2, title, 3, name, name, song];
        data.extend(tags.into_iter().flat_map(u32::to_le_bytes));
        data.extend([0; 64]);
        data.extend(
            [0, other, 0, 0, first, 0, 0, other, 1]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        data
    }

    #[test]
    fn fpl_preserves_order_duplicates_and_cached_tags() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Set.FPL");
        std::fs::write(&path, sample()).unwrap();
        let import = read(&path, Language::French).unwrap();
        assert_eq!(import.name, "Set");
        assert_eq!(import.skipped, 1);
        assert_eq!(import.tracks.len(), 3);
        assert_eq!(import.tracks[0].file, r"D:\Música\#1.flac");
        assert_eq!(
            import.tracks[1].file,
            dir.path().join("Dos.mp3").to_str().unwrap()
        );
        assert_eq!(import.tracks[2].file, import.tracks[0].file);
        let set = read_past_set(&path, Language::French, &PastOrchestras::default()).unwrap();
        assert_eq!(set.tracks[0].title, "La yumba");
        assert_eq!(set.tracks[0].artist.as_deref(), Some("Pugliese"));
    }

    #[test]
    fn rejects_truncated_fpl_and_invalid_offsets() {
        let mut data = sample();
        for end in 0..data.len() {
            assert!(binary(Path::new("."), &data[..end]).is_none());
        }
        let offset = data.len() - 8;
        data[offset..offset + 4].fill(255);
        assert!(binary(Path::new("."), &data).is_none());
    }

    #[test]
    fn fplite_reads_raw_paths_and_skips_streams() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Set.fplite");
        std::fs::write(&path, "\u{feff}file://C:\\Música\\100% #2.mp3\r\n\r\nhttps://radio.example/live.mp3\r\nfile-relative://Uno.flac").unwrap();
        let import = read(&path, Language::French).unwrap();
        assert_eq!(import.skipped, 1);
        assert_eq!(import.tracks[0].file, r"C:\Música\100% #2.mp3");
        assert_eq!(
            import.tracks[1].file,
            dir.path().join("Uno.flac").to_str().unwrap()
        );
    }
}
