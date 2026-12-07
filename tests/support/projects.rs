// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn disambiguates_paths_with_short_or_identical_suffixes() {
    let root = PathBuf::from("/");
    let short = PathBuf::from("project");
    let absolute = root.join(&short);
    let sibling = PathBuf::from("work").join(&short);
    let labels = path_labels(
        [
            root.clone(),
            short.clone(),
            absolute.clone(),
            sibling.clone(),
        ]
        .into_iter(),
    );
    assert_eq!(labels[&root], root.to_string_lossy());
    assert_eq!(labels[&short], short.to_string_lossy());
    assert_eq!(labels[&absolute], absolute.to_string_lossy());
    assert_eq!(labels[&sibling], "work/project");
}
