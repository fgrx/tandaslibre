"""Local inference only. Text crosses the process boundary via anonymous pipes."""
import json
import os
import sys

mode, directory = sys.argv[1:3]
if mode == "whisper":
    from faster_whisper import WhisperModel

    model = WhisperModel(directory, device="cpu", compute_type="int8",
                         local_files_only=True, cpu_threads=4)
    karaoke = len(sys.argv) > 4 and sys.argv[4] == "karaoke"
    with open(sys.argv[3], "rb") as audio:
        segments, _ = model.transcribe(audio, language="es", beam_size=3,
                                        word_timestamps=karaoke,
                                        condition_on_previous_text=False)
        if not karaoke:
            lines = [{"start": s.start, "end": s.end, "text": s.text.strip()}
                     for s in segments if s.text.strip()]
        else:
            lines = []
            def phrase(words):
                if not words:
                    return
                text = "".join(w.word for w in words).strip()
                start = max(words[0].start, lines[-1]["end"] if lines else 0)
                end = words[-1].end
                if end > start and any(c.isalpha() for c in text):
                    lines.append({"start": start, "end": end, "text": text})

            for segment in segments:
                group = []
                for word in segment.words or []:
                    if group and (word.start - group[-1].end >= 0.8
                                  or word.end - group[0].start > 5.5
                                  or sum(len(w.word) for w in group) + len(word.word) > 46):
                        phrase(group)
                        group = []
                    group.append(word)
                    if word.word.endswith((".", "!", "?", ";", ",")):
                        phrase(group)
                        group = []
                phrase(group)
            # Whisper can turn instrumental bleed into a series of isolated
            # syllables. Ignore a sparse lead-in separated from the first verse.
            for i in range(1, len(lines)):
                if len(lines[i - 1]["text"]) > 6:
                    break
                if (lines[i]["start"] - lines[i - 1]["end"] >= 12
                        and len(lines[i]["text"]) >= 12):
                    lines = lines[i:]
                    break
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
