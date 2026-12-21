"""Local inference only. Text crosses the process boundary via anonymous pipes."""
import json
import os
import sys

mode, directory = sys.argv[1:3]
if mode == "whisper":
    from faster_whisper import WhisperModel

    model = WhisperModel(directory, device="cpu", compute_type="int8",
                         local_files_only=True, cpu_threads=4)
    with open(sys.argv[3], "rb") as audio:
        segments, _ = model.transcribe(audio, language="es", beam_size=3,
                                        condition_on_previous_text=False)
        lines = [{"start": s.start, "end": s.end, "text": s.text.strip()}
                 for s in segments if s.text.strip()]
else:
    import ctranslate2
    import sentencepiece

    def tokenizer(side):
        return sentencepiece.SentencePieceProcessor(
            model_file=os.path.join(directory, side + ".spm"))

    src, dst = tokenizer("source"), tokenizer("target")
    model = ctranslate2.Translator(directory, device="cpu", compute_type="int8",
                                  intra_threads=4)
    original = json.load(sys.stdin.buffer)
    inputs = [src.encode(line, out_type=str) + ["</s>"] for line in original]
    results = model.translate_batch(inputs, beam_size=3, max_batch_size=16)
    lines = [dst.decode(result.hypotheses[0]) for result in results]

sys.stdout.buffer.write(json.dumps(lines, ensure_ascii=False).encode("utf-8"))
