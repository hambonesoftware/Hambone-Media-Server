//! Kodi-style local NFO metadata fallback. Read only from the exact media basename.
//! No online lookups, external entities, DTD, URLs, or arbitrary paths.
use crate::catalog::Metadata;
use roxmltree::{Document, Node, ParsingOptions};
use std::{io::Read, path::Path};

const MAX_BYTES: usize = 64 * 1024;
const MAX_NODES: u32 = 2048;
const MAX_FIELD: usize = 4096;

pub fn read(root: &Path, rel: &str) -> Option<Metadata> {
    if !crate::relative_path_is_safe(Path::new(rel)) {
        return None;
    }
    let original = root.join(rel).with_extension("nfo");
    let file_type = std::fs::symlink_metadata(&original).ok()?.file_type();
    if !file_type.is_file() || file_type.is_symlink() {
        return None;
    }
    let side = original.canonicalize().ok()?;
    if !side.starts_with(root)
        || side.parent()? != original.parent()?.canonicalize().ok()?.as_path()
    {
        return None;
    }
    let file = std::fs::File::open(side).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    parse(&bytes)
}

fn plain(node: Node<'_, '_>) -> Option<String> {
    if node.children().any(|n| n.is_element()) {
        return None;
    }
    let mut out = String::new();
    for n in node.children().filter(|n| n.is_text()) {
        let text = n.text()?;
        if out.len() + text.len() > MAX_FIELD {
            return None;
        }
        out.push_str(text);
    }
    let text = out.trim().to_owned();
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        None
    } else {
        Some(text)
    }
}
fn first(root: Node<'_, '_>, name: &str) -> Option<String> {
    root.children()
        .find(|n| {
            n.is_element() && n.tag_name().namespace().is_none() && n.tag_name().name() == name
        })
        .and_then(plain)
}
fn all(root: Node<'_, '_>, name: &str) -> Option<String> {
    let values = root
        .children()
        .filter(|n| {
            n.is_element() && n.tag_name().namespace().is_none() && n.tag_name().name() == name
        })
        .filter_map(plain)
        .collect::<Vec<_>>();
    if values.is_empty() {
        return None;
    }
    let joined = values.join(", ");
    (joined.len() <= MAX_FIELD).then_some(joined)
}
fn number(root: Node<'_, '_>, name: &str, min: i64, max: i64) -> Option<i64> {
    first(root, name)
        .and_then(|s| s.parse().ok())
        .filter(|n| (min..=max).contains(n))
}
fn parse(bytes: &[u8]) -> Option<Metadata> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}');
    // Explicitly reject any DTD (including the empty one), not just unsafe
    // expansion. Refuse namespace definitions, which NFO doesn't need.
    if text.contains("<!DOCTYPE") || text.contains("xmlns") {
        return None;
    }
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        entity_resolver: None,
    };
    let doc = Document::parse_with_options(text, options).ok()?;
    let root = doc.root_element();
    if root.tag_name().namespace().is_some()
        || !matches!(
            root.tag_name().name(),
            "movie" | "episodedetails" | "tvshow" | "musicvideo" | "album" | "artist"
        )
    {
        return None;
    }
    let title = first(root, "title").or_else(|| first(root, "name"));
    let year = number(root, "year", 1800, 2200).or_else(|| {
        let date = first(root, "premiered")?;
        let bytes = date.as_bytes();
        if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
            return None;
        }
        date.get(..4)?
            .parse::<i64>()
            .ok()
            .filter(|n| (1800..=2200).contains(n))
    });
    let genre = all(root, "genre");
    let summary = first(root, "plot").or_else(|| first(root, "outline"));
    // Age classifications only. Numeric critic ratings must not become
    // parental-rating strings.
    let rating_fields = root
        .children()
        .filter(|n| {
            n.is_element()
                && n.tag_name().namespace().is_none()
                && matches!(n.tag_name().name(), "mpaa" | "certification")
        })
        .collect::<Vec<_>>();
    // Conflicting or malformed repeated classification tags fail closed rather
    // than silently choosing the least restrictive label.
    let rating = rating_fields
        .first()
        .and_then(|n| plain(*n))
        .filter(|first| {
            rating_fields
                .iter()
                .all(|n| plain(*n).is_some_and(|v| v.eq_ignore_ascii_case(first)))
        });

    let series = first(root, "showtitle");
    let season = number(root, "season", 0, 10_000);
    let episode = number(root, "episode", 0, 100_000);
    let artist = all(root, "artist");
    let album = first(root, "album");
    let original_title = first(root, "originaltitle");
    let tagline = first(root, "tagline");
    let studio = all(root, "studio");
    let director = all(root, "director");
    let names = root
        .children()
        .filter(|n| {
            n.is_element() && n.tag_name().namespace().is_none() && n.tag_name().name() == "actor"
        })
        .filter_map(|n| first(n, "name"))
        .collect::<Vec<_>>();
    let names = names.join(", ");
    let cast = (!names.is_empty() && names.len() <= MAX_FIELD).then_some(names);
    let runtime_minutes = number(root, "runtime", 1, 10080);
    let has_any = original_title.is_some()
        || tagline.is_some()
        || studio.is_some()
        || director.is_some()
        || cast.is_some()
        || runtime_minutes.is_some()
        || title.is_some()
        || year.is_some()
        || genre.is_some()
        || summary.is_some()
        || rating.is_some()
        || series.is_some()
        || season.is_some()
        || episode.is_some()
        || artist.is_some()
        || album.is_some();
    has_any.then_some(Metadata {
        title,
        year,
        genre,
        summary,
        rating,
        series,
        season,
        episode,
        artist,
        album,
        original_title,
        tagline,
        studio,
        director,
        cast,
        runtime_minutes,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nfo_text_only_and_reject_malicious_xml() {
        let doc=b"<?xml version='1.0'?><episodedetails><title>Fish &amp; Chips</title><showtitle>Example</showtitle><premiered>2026-01-02</premiered><season>2</season><episode>3</episode><genre>Drama</genre><genre>Comedy</genre><plot><![CDATA[Plain summary]]></plot><mpaa>TV-PG</mpaa><ratings><rating>99</rating></ratings><thumb>https://example.invalid/poster.jpg</thumb></episodedetails>";
        let m = parse(doc).unwrap();
        assert_eq!(m.title.as_deref(), Some("Fish & Chips"));
        assert_eq!(m.series.as_deref(), Some("Example"));
        assert_eq!(m.year, Some(2026));
        assert_eq!(m.season, Some(2));
        assert_eq!(m.episode, Some(3));
        assert_eq!(m.genre.as_deref(), Some("Drama, Comedy"));
        assert_eq!(m.summary.as_deref(), Some("Plain summary"));
        assert_eq!(m.rating.as_deref(), Some("TV-PG"));
        assert!(parse(
            b"<movie><title>Fixture</title><mpaa>G</mpaa><certification>R</certification></movie>"
        )
        .unwrap()
        .rating
        .is_none());
        assert!(!serde_json::to_string(&m).unwrap().contains("https://"));
        for invalid in [
            b"<!DOCTYPE movie [<!ENTITY xxe SYSTEM 'file:///etc/passwd'>]><movie><title>&xxe;</title></movie>".as_slice(),
            b"<!DOCTYPE movie><movie><title>no</title></movie>".as_slice(),
            b"<movie><title>&unknown;</title></movie>".as_slice(),
            b"<movie xmlns='http://example.invalid'><title>no</title></movie>".as_slice(),
            b"<movie><title>unterminated".as_slice(),
            b"<movie><title><nested>not plain</nested></title></movie>".as_slice(),
            b"<movie><thumb>https://example.invalid</thumb></movie>".as_slice(),
        ] {
            assert!(parse(invalid).is_none());
        }
        assert!(parse(&vec![b'x'; MAX_BYTES + 1]).is_none());
    }
    #[tokio::test]
    async fn scan_precedence_json_and_manual_over_nfo() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.mp4"), b"fixture").unwrap();
        std::fs::write(root.join("a.nfo"), b"<movie><title>NFO</title></movie>").unwrap();
        let s = crate::state(
            crate::open_database(&dir.path().join("db")).unwrap(),
            root.canonicalize().unwrap(),
        )
        .unwrap();
        crate::catalog::scan_all(&s).await.unwrap();
        fn value(s: &crate::AppState) -> String {
            let c = s.db.lock().unwrap();
            c.query_row("SELECT value FROM metadata", [], |r| r.get(0))
                .unwrap()
        }
        assert!(value(&s).contains("NFO"));
        std::fs::write(root.join("a.json"), br#"{"title":"JSON"}"#).unwrap();
        crate::catalog::scan_all(&s).await.unwrap();
        assert!(value(&s).contains("JSON"));
        {
            let c = s.db.lock().unwrap();
            c.execute(
                "UPDATE metadata SET manual=1,value=?1",
                [r#"{"title":"Manual"}"#],
            )
            .unwrap();
        }
        std::fs::remove_file(root.join("a.json")).unwrap();
        crate::catalog::scan_all(&s).await.unwrap();
        assert!(value(&s).contains("Manual"));
    }
}
