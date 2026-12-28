//! Opaque handles for local images already named by assistant file links.
//! This module never reads a path, follows a URL or authorizes a file itself.
use sha2::{Digest, Sha256};

pub fn image(path: &str) -> bool {
    let drive = path.as_bytes();
    let absolute = (drive.len() > 3 && drive[0].is_ascii_alphabetic() && drive[1..3] == *b":/")
        || (path.starts_with('/') && !path.starts_with("//"));
    absolute
        && !path.contains("://")
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|part| part == "." || part == "..")
        && matches!(
            super::file_links::kind(path),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp")
        )
}

pub fn hash(path: &str) -> String {
    Sha256::digest(path.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn reference(thread: &str, path: &str) -> Option<String> {
    (uuid::Uuid::parse_str(thread).is_ok() && image(path))
        .then(|| format!("linked:{thread}:{}", hash(path)))
}

pub fn parse(reference: &str) -> Option<(&str, &str)> {
    let (thread, hash) = reference.strip_prefix("linked:")?.split_once(':')?;
    (uuid::Uuid::parse_str(thread).is_ok()
        && hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some((thread, hash))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linked_images_are_local_normalized_paths_and_opaque_exact_thread_handles() {
        let thread = "00000000-0000-4000-8000-000000000071";
        let raw = "[Ảnh gameplay](/D:/Temp/sample-output/screen.png)";
        let paths = super::super::file_links::links(raw);
        assert_eq!(paths, ["D:/Temp/sample-output/screen.png"]);
        let reference = reference(thread, &paths[0]).unwrap();
        assert!(!reference.contains("Temp"));
        assert_eq!(parse(&reference), Some((thread, hash(&paths[0]).as_str())));
        assert!(super::reference(thread, "https://example.com/a.png").is_none());
        assert!(super::reference(thread, "http://example.com/a.png").is_none());
        assert!(super::reference(thread, "//server/share/a.png").is_none());
        assert!(super::reference(thread, "C:/x/../a.png").is_none());
        assert!(super::reference(thread, "C:/x/a.pdf").is_none());
        for reference in [
            "linked:x:123",
            "linked:00000000-0000-4000-8000-000000000071:C:/file.png",
        ] {
            assert!(parse(reference).is_none());
        }
    }
}
