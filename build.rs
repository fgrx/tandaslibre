use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let directory = "assets/builtin-tracks";
    let classics = "discography/classics/artists.tsv";
    println!("cargo:rerun-if-changed={classics}");
    let artists = fs::read_to_string(classics)?;
    let retired: std::collections::HashSet<_> = artists
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once('\t').map(|(name, _)| name))
        .collect();
    println!("cargo:rerun-if-changed={directory}");
    let mut manifests = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    manifests.sort();

    let mut pending = String::new();
    for path in manifests
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "tsv"))
    {
        let contents = fs::read_to_string(path)?;
        for line in contents.lines().skip(1) {
            if line
                .split('\t')
                .nth(1)
                .is_some_and(|name| retired.contains(name))
            {
                continue;
            }
            if matches!(line.split('\t').nth(6), Some("review" | "auto")) {
                pending.push_str(line);
                pending.push('\n');
            }
        }
    }

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    println!("cargo:rerun-if-changed=releases");
    let mut notes = Vec::new();
    for entry in fs::read_dir("releases")? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let version = path.file_stem().unwrap().to_string_lossy();
            notes.push(format!("({version:?}, {:?})", fs::read_to_string(&path)?));
        }
    }
    notes.sort();
    fs::write(
        output.join("release-notes.rs"),
        format!("&[{}]", notes.join(",\n")),
    )?;
    fs::write(output.join("recordings-to-review.tsv"), pending)
}
