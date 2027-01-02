pub fn exercise(data: &[u8]) {
    let input = String::from_utf8_lossy(data);
    let Ok(bookmarks) = compass_xdg::bookmarks::parse(&input) else {
        return;
    };

    for bookmark in &bookmarks {
        let _ = compass_xdg::bookmarks::from_file_uri(&bookmark.href);
    }

    let _ = compass_xdg::bookmarks::serialize(&bookmarks);
}

#[cfg(test)]
mod tests {
    use super::exercise;

    #[test]
    fn arbitrary_bytes_do_not_panic_during_xbel_parse_decode_and_serialize() {
        for byte in u8::MIN..=u8::MAX {
            exercise(&[byte]);
        }

        let all_bytes: Vec<u8> = (u8::MIN..=u8::MAX).collect();
        exercise(&all_bytes);
        exercise(include_bytes!("../corpus/xbel/seed-bookmarks.xbel"));
    }
}
