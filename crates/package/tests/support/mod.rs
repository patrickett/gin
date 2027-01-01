//! Helpers the tests of this crate share.

#![allow(dead_code)]
use std::fs;
use std::path::Path;

pub fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
