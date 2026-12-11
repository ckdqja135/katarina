//! 번역 표 조각(`src/<언어>/**/*.tsv`)을 모두 찾아 `include_str!` 목록을 만든다. 조각을 더하거나 빼도 `lib.rs`를
//! 고칠 필요가 없게 한다(번역하는 사람마다 자기 조각 파일만 고친다).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// `dir` 아래의 `.tsv` 파일들(정렬).
fn tsv_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            tsv_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "tsv") {
            out.push(path);
        }
    }
}

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let src = root.join("src");
    // 조각을 더하거나 지워도 다시 만든다.
    println!("cargo:rerun-if-changed=src");
    let mut code = String::from("/// 언어 코드의 번역 표 조각들: (조각 이름, 내용).\n");
    code.push_str(
        "pub(crate) fn fragments(code: &str) -> &'static [(&'static str, &'static str)] {\n    match code {\n",
    );
    let mut languages: Vec<PathBuf> = fs::read_dir(&src)
        .expect("read src")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    languages.sort();
    for dir in languages {
        let Some(code_name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let mut files = Vec::new();
        tsv_files(&dir, &mut files);
        files.sort();
        if files.is_empty() {
            continue;
        }
        let _ = writeln!(code, "        {code_name:?} => &[");
        for file in files {
            let name = file
                .strip_prefix(&dir)
                .expect("under the language folder")
                .to_string_lossy()
                .replace('\\', "/");
            let _ = writeln!(
                code,
                "            ({name:?}, include_str!({:?})),",
                file.to_string_lossy()
            );
        }
        code.push_str("        ],\n");
    }
    code.push_str("        _ => &[],\n    }\n}\n");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("fragments.rs");
    fs::write(out, code).expect("write fragments.rs");
}
