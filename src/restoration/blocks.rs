use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Result, Write},
    path::Path,
};

pub(super) fn blocks(
    input: &Path,
    output: Option<&Path>,
    channels: usize,
    frames: usize,
    latency: usize,
    mut process: impl FnMut(usize, &[Vec<f32>], &mut [Vec<f32>]),
) -> Result<()> {
    let file = File::open(input)?;
    let stride = channels * 4;
    let bytes = file.metadata()?.len();
    if !bytes.is_multiple_of(stride as u64) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let length = bytes / stride as u64;
    let mut reader = BufReader::new(file);
    let mut writer = output.map(File::create).transpose()?.map(BufWriter::new);
    let mut block = vec![0; frames * stride];
    let mut source = vec![vec![0.0; frames]; channels];
    let mut target = source.clone();
    let mut joined = vec![0; frames * stride];
    let total_blocks = length.div_ceil(frames as u64) + latency as u64;
    for index in 0..total_blocks {
        let remaining = length.saturating_sub(index * frames as u64);
        let count = remaining.min(frames as u64) as usize * stride;
        reader.read_exact(&mut block[..count])?;
        block[count..].fill(0);
        for (channel, source) in source.iter_mut().enumerate() {
            for (sample, frame) in source.iter_mut().zip(block.chunks_exact(stride)) {
                let start = channel * 4;
                *sample = f32::from_le_bytes(frame[start..start + 4].try_into().unwrap());
            }
        }
        process(count / stride, &source, &mut target);
        if let Some(writer) = writer.as_mut().filter(|_| index >= latency as u64) {
            for (channel, target) in target.iter().enumerate() {
                for (sample, frame) in target.iter().zip(joined.chunks_exact_mut(stride)) {
                    let start = channel * 4;
                    frame[start..start + 4].copy_from_slice(&sample.to_le_bytes());
                }
            }
            let written = (index - latency as u64) * frames as u64;
            let count = (length - written).min(frames as u64) as usize * stride;
            writer.write_all(&joined[..count])?;
        }
    }
    if let Some(mut writer) = writer {
        writer.flush()?;
    }
    Ok(())
}
