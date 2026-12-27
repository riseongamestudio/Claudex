//! Models by their line, so that a long list of them is a few names and the
//! versions of one.
use crate::{ModelFamily, ModelVersion};
use slint::{ModelRc, VecModel};
use std::rc::Rc;

/// The name of a line, and which of it: "GPT 6.1 Sol" is the 6.1 of Sol.
fn parts(label: &str) -> (String, String) {
    let words: Vec<&str> = label.split_whitespace().collect();
    let version = |word: &&str| {
        word.starts_with(|c: char| c.is_ascii_digit())
            && word.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    let Some(at) = words.iter().position(version) else {
        return (label.trim().to_owned(), String::new());
    };
    // What stands in brackets says more of the version.
    let (more, after): (Vec<&str>, Vec<&str>) = words[at + 1..]
        .iter()
        .partition(|word| word.starts_with('('));
    let name = if after.is_empty() {
        words[..at].join(" ")
    } else {
        after.join(" ")
    };
    if name.is_empty() {
        return (label.trim().to_owned(), String::new());
    }
    let version = [&[words[at]], &more[..]].concat().join(" ");
    (name, version)
}

fn grouped(labels: &[String]) -> Vec<(String, Vec<(String, usize)>)> {
    let mut found: Vec<(String, Vec<(String, usize)>)> = vec![];
    for (index, label) in labels.iter().enumerate() {
        let (name, version) = parts(label);
        match found.iter_mut().find(|(known, _)| *known == name) {
            Some((_, versions)) => versions.push((version, index)),
            None => found.push((name, vec![(version, index)])),
        }
    }
    found
}

pub fn families(labels: &[String]) -> ModelRc<ModelFamily> {
    let rows = grouped(labels).into_iter().map(|(name, versions)| {
        let versions = versions.into_iter().map(|(label, index)| ModelVersion {
            label: label.into(),
            index: index as i32,
        });
        ModelFamily {
            name: name.into(),
            versions: ModelRc::from(Rc::new(VecModel::from_iter(versions))),
        }
    });
    ModelRc::from(Rc::new(VecModel::from_iter(rows)))
}

pub fn version_of(label: &str) -> String {
    parts(label).1
}

/// The line a model is of.
pub fn family_of(labels: &[String], index: usize) -> i32 {
    let has = |(_, versions): &(String, Vec<(String, usize)>)| {
        versions.iter().any(|(_, known)| *known == index)
    };
    grouped(labels)
        .iter()
        .position(has)
        .map_or(-1, |at| at as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_stand_under_the_name_of_their_line() {
        let labels = [
            "Opus 5.6",
            "Sonnet 5.6",
            "Opus 5.5",
            "GPT 6.1 Sol",
            "GPT 5.5 Codex",
            "Sonnet 5 (1M)",
            "GPT 6.1",
            "o-nhanh",
        ]
        .map(String::from);
        let told: Vec<_> = grouped(&labels)
            .into_iter()
            .map(|(name, versions)| {
                let versions: Vec<_> = versions.into_iter().map(|(label, _)| label).collect();
                format!("{name}: {}", versions.join(", "))
            })
            .collect();
        assert_eq!(
            told,
            [
                "Opus: 5.6, 5.5",
                "Sonnet: 5.6, 5 (1M)",
                "Sol: 6.1",
                "Codex: 5.5",
                "GPT: 6.1",
                "o-nhanh: "
            ]
        );
        assert_eq!(family_of(&labels, 2), 0);
        assert_eq!(family_of(&labels, 5), 1);
        assert_eq!(family_of(&labels, 40), -1);
    }
}
