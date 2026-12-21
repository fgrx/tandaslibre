use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufRead, Read, Write},
    path::Path,
};

pub(super) fn verified(path: &Path, expected: &str) -> Result<bool> {
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    let mut digest = Sha256::new();
    let mut file = io::BufReader::new(file);
    loop {
        let chunk = file.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        digest.update(chunk);
        let len = chunk.len();
        file.consume(len);
    }
    Ok(hex::encode(digest.finalize()) == expected)
}

// Keep partial downloads across retries. Only publish a complete, verified file.
pub(super) fn fetch(
    url: &str,
    destination: &Path,
    size: u64,
    sha256: &str,
    progress: impl Fn(u8),
) -> Result<()> {
    if verified(destination, sha256)? {
        return Ok(());
    }
    let part = destination.with_extension("part");
    let offset = fs::metadata(&part).map_or(0, |m| m.len());
    if offset != size {
        let agent = crate::update::agent(1200);
        let mut response = if offset > 0 && offset < size {
            match agent
                .get(url)
                .header("Range", format!("bytes={offset}-"))
                .call()
            {
                Err(ureq::Error::StatusCode(416)) => agent.get(url).call()?,
                result => result?,
            }
        } else {
            agent.get(url).call()?
        };
        let start = match response.status().as_u16() {
            200 => 0,
            206 if response
                .headers()
                .get("Content-Range")
                .and_then(|v| v.to_str().ok())
                == Some(&format!("bytes {offset}-{}/{size}", size - 1)) =>
            {
                offset
            }
            status => anyhow::bail!("Unexpected download response: {status}"),
        };
        let mut out = File::options()
            .create(true)
            .write(true)
            .truncate(start == 0)
            .append(start > 0)
            .open(&part)?;
        let mut reader = response.body_mut().as_reader();
        let mut buffer = [0; 65536];
        let mut total = start;
        progress((100 * total / size) as u8);
        loop {
            let count = reader.read(&mut buffer).context("Network read failed")?;
            if count == 0 {
                break;
            }
            let before = total * 100 / size;
            total += count as u64;
            ensure!(total <= size, "Unexpected file size");
            out.write_all(&buffer[..count])?;
            if total * 100 / size != before {
                progress((total * 100 / size) as u8);
            }
        }
        ensure!(total == size, "Network read failed: incomplete file");
    }
    if !verified(&part, sha256)? {
        fs::remove_file(&part)?;
        anyhow::bail!("SHA256 mismatch");
    }
    fs::rename(part, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publishes_only_verified_downloads_and_reuses_them_offline() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("model.pt");
        let part = file.with_extension("part");
        let hash = hex::encode(Sha256::digest(b"abc"));
        fs::write(&file, b"old")?;
        fs::write(&part, b"bad")?;
        assert!(fetch("", &file, 3, &hash, |_| {}).is_err());
        assert!(!part.exists());
        assert_eq!(fs::read(&file)?, b"old");
        fs::write(&part, b"abc")?;
        fetch("", &file, 3, &hash, |_| {})?;
        fetch("", &file, 3, &hash, |_| {})?;
        assert_eq!(fs::read(file)?, b"abc");
        Ok(())
    }
}
