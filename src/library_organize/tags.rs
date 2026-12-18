use super::{Result, Track};
use lofty::{
    config::{ParseOptions, WriteOptions},
    file::TaggedFileExt,
    mp4::{Atom, AtomData, AtomIdent, Ilst},
    ogg::tag::VorbisComments,
    probe::Probe,
    tag::{
        items::popularimeter::{Popularimeter, StarRating},
        ItemKey, Tag, TagExt, TagType,
    },
};
use std::path::Path;

// Some encoders leave padding outside the ID3 tag before the first MPEG frame.
fn parse_options() -> ParseOptions {
    ParseOptions::new().max_junk_bytes(64 * 1024)
}

fn read(path: &Path) -> Result<lofty::file::TaggedFile> {
    Ok(Probe::open(path)?
        .options(parse_options().read_properties(false))
        .guess_file_type()?
        .read()?)
}

pub(super) fn supported(path: &Path) -> bool {
    read(path).is_ok_and(|file| {
        matches!(
            file.primary_tag_type(),
            TagType::Id3v2 | TagType::VorbisComments | TagType::Mp4Ilst
        )
    })
}

pub(super) fn write(path: &Path, track: &Track, rating: Option<u8>) -> Result<()> {
    let mut file = read(path)?;
    let tag_type = file.primary_tag_type();
    let mut tag = file.remove(tag_type).unwrap_or_else(|| Tag::new(tag_type));
    let set = |tag: &mut Tag, key, value: Option<&str>| {
        tag.remove_key(key);
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            tag.insert_text(key, value.to_owned());
        }
    };
    set(&mut tag, ItemKey::TrackTitle, Some(&track.title));
    set(&mut tag, ItemKey::TrackArtist, Some(&track.artist));
    set(&mut tag, ItemKey::Genre, Some(&track.genre));
    set(&mut tag, ItemKey::RecordingDate, track.date.as_deref());
    set(&mut tag, ItemKey::Comment, track.comment.as_deref());

    // Mixxx has no singer column. Its Grouping field reads TIT1/GRP1, GROUPING or ©grp.
    if !track.cortina {
        let singers = if track.instrumental {
            "Instrumental"
        } else {
            &track.singers
        };
        set(&mut tag, ItemKey::ContentGroup, Some(singers));
        if tag.get(ItemKey::AppleId3v2ContentGroup).is_some() {
            set(&mut tag, ItemKey::AppleId3v2ContentGroup, Some(singers));
        }
    }
    let bpm = track.bpm.map(|value| value.to_string());
    let integer_bpm = track.bpm.map(|value| value.round().to_string());
    match tag_type {
        TagType::VorbisComments => {
            set(&mut tag, ItemKey::Bpm, bpm.as_deref());
            let mut tag = VorbisComments::from(tag);
            tag.remove("TEMPO").for_each(drop);
            tag.remove("RATING").for_each(drop);
            if let Some(rating) = rating {
                tag.insert("RATING".into(), rating.to_string());
            }
            tag.save_to_path(path, WriteOptions::default())?;
        }
        TagType::Mp4Ilst => {
            set(&mut tag, ItemKey::Bpm, bpm.as_deref());
            set(&mut tag, ItemKey::IntegerBpm, integer_bpm.as_deref());
            let mut tag = Ilst::from(tag);
            let key = AtomIdent::Fourcc(*b"rate");
            tag.remove(&key).for_each(drop);
            if let Some(rating) = rating {
                tag.insert(Atom::new(key, AtomData::UTF8(rating.to_string())));
            }
            tag.save_to_path(path, WriteOptions::default())?;
        }
        TagType::Id3v2 => {
            set(&mut tag, ItemKey::IntegerBpm, integer_bpm.as_deref());
            let stars = match rating {
                Some(1) => Some(StarRating::One),
                Some(2) => Some(StarRating::Two),
                Some(3) => Some(StarRating::Three),
                Some(4) => Some(StarRating::Four),
                Some(5) => Some(StarRating::Five),
                _ => None,
            };
            let rating = stars.map(|stars| Popularimeter::musicbee(stars, 0).to_string());
            set(&mut tag, ItemKey::Popularimeter, rating.as_deref());
            let options = WriteOptions::new().parse_options(parse_options());
            tag.save_to_path(path, options)?;
        }
        _ => return Err("Unsupported audio tag format".into()),
    }
    Ok(())
}

#[test]
fn rewrites_id3_with_padding_before_mpeg_frames() {
    let tmp = tempfile::Builder::new().suffix(".mp3").tempfile().unwrap();
    let mut bytes = b"ID3\x04\0\0\0\0\0\0".to_vec();
    bytes.resize(10 + 1862, 0);
    let mut frame = [0; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
    bytes.extend(frame.repeat(4));
    std::fs::write(tmp.path(), &bytes).unwrap();
    let track = Track {
        id: 1,
        path: String::new(),
        title: "Song".into(),
        artist: "Orchestra".into(),
        genre: "Tango".into(),
        singers: String::new(),
        instrumental: true,
        date: None,
        bpm: None,
        rating: None,
        comment: None,
        cortina: false,
        user: true,
    };
    assert!(supported(tmp.path()));
    write(tmp.path(), &track, None).unwrap();
    let tagged = read(tmp.path()).unwrap();
    let tag = tagged.primary_tag().unwrap();
    assert_eq!(tag.get_string(ItemKey::TrackTitle), Some("Song"));
    assert!(std::fs::read(tmp.path()).unwrap().ends_with(&bytes[10..]));
}
