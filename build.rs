use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let directory = "assets/builtin-tracks";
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
            if matches!(line.split('\t').nth(6), Some("review" | "auto")) {
                pending.push_str(line);
                pending.push('\n');
            }
        }
    }

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    fs::write(output.join("recordings-to-review.tsv"), pending)
}
