"""Run a locally cached Cohere Transcribe 2 model on 16 kHz mono PCM."""

import gc
import math
import re
import wave

RATE = 16000
LANGUAGES = frozenset("ar de el en es fr it ja ko nl pl pt vi zh".split())
ISO_639_2 = dict(zip(
    "ara deu ell eng spa fra ita jpn kor nld pol por vie zho ger gre fre dut chi".split(),
    "ar de el en es fr it ja ko nl pl pt vi zh de el fr nl zh".split(),
))
SENTENCE_END = re.compile(r'[.!?。！？…]["\'”’」』）)]*$')


def model_language(language):
    code = re.split("[-_]", (language or "").strip().lower(), maxsplit=1)[0]
    code = ISO_639_2.get(code, code)
    return code if code in LANGUAGES else None


def pcm_chunks(wav, np):
    """Read at most 30 seconds. Prefer a quiet cut near the end of each chunk."""
    while wav.tell() < wav.getnframes():
        start = wav.tell()
        count = min(30 * RATE, wav.getnframes() - start)
        raw = wav.readframes(count)
        if len(raw) != count * 2:
            raise ValueError("暫存 WAV 音訊不完整")
        samples = np.frombuffer(raw, dtype="<i2").astype(np.float32) / 32768
        if wav.tell() < wav.getnframes():
            frame_size = RATE // 50
            tail = samples[-5 * RATE:].reshape(-1, frame_size)
            energy = (tail * tail).mean(axis=1)
            smooth_energy = np.convolve(energy, np.ones(5), mode="valid")
            cut = count - 5 * RATE + (int(smooth_energy.argmin()) + 2) * frame_size
            wav.setpos(start + cut)
            samples = samples[:cut]
        yield start / RATE, samples


def subtitle_cues(alignment, offset, duration):
    """Reuse the decoded transcript so punctuation and spacing survive alignment."""
    transcript = " ".join(alignment["text"].split())
    if not transcript:
        return
    words = alignment["chunks"]
    if not words or alignment["unaligned_words"]:
        # shortcut: time the full chunk, retry on shorter audio if word timing is required.
        yield offset, offset + duration, transcript
        return

    positions = []
    cursor = 0
    previous_end = 0
    for word in words:
        text = word["text"].strip()
        match = re.search(re.escape(text), transcript[cursor:], flags=re.IGNORECASE) if text else None
        start, end = word["timestamp"]
        if not match or not (math.isfinite(start) and math.isfinite(end)):
            yield offset, offset + duration, transcript
            return
        start = max(previous_end, start)
        end = min(duration, end)
        if end <= start:
            yield offset, offset + duration, transcript
            return
        begin = cursor + match.start()
        cursor += match.end()
        positions.append((begin, start, end))
        previous_end = end

    begin = 0
    start = positions[0][1]
    for index, (_, word_start, end) in enumerate(positions):
        next_position = positions[index + 1] if index + 1 < len(positions) else None
        text_end = next_position[0] if next_position else len(transcript)
        text = transcript[begin:text_end].strip()
        if (next_position is None or SENTENCE_END.search(text)
                or next_position[1] - end >= 0.6 or end - start >= 6 or len(text) >= 64):
            yield offset + start, offset + end, text
            begin = text_end
            if next_position:
                start = next_position[1]


def timestamp(seconds):
    millis = round(seconds * 1000)
    seconds, millis = divmod(millis, 1000)
    minutes, seconds = divmod(seconds, 60)
    hours, minutes = divmod(minutes, 60)
    return f"{hours:02d}:{minutes:02d}:{seconds:02d},{millis:03d}"


def select_gpu(torch):
    if not torch.cuda.is_available():
        return None
    count = torch.cuda.device_count()
    rocm = bool(torch.version.hip)
    for index in range(count):
        try:
            sample = torch.ones(
                (4, 4), device=f"cuda:{index}", dtype=torch.float16 if rocm else torch.float32,
            )
            if (sample @ sample).sum().item() == 64:
                torch.cuda.set_device(index)
                return "rocm" if rocm else "cuda"
        except (RuntimeError, AssertionError):
            continue
    if count:
        raise RuntimeError("沒有 GPU 通過運算檢查")
    return None


def transcribe_on_device(model_dir, audio, srt, language, backend, progress, live):
    import numpy as np
    import torch
    from transformers import AutoModelForSpeechSeq2Seq, AutoProcessor

    # PyTorch exposes ROCm devices through the same API as CUDA.
    device = "cpu" if backend == "cpu" else "cuda"
    if backend == "rocm":
        dtype = torch.float16
    elif device == "cuda" and torch.cuda.is_bf16_supported(including_emulation=False):
        dtype = torch.bfloat16
    else:
        dtype = torch.float32
    processor = AutoProcessor.from_pretrained(model_dir, local_files_only=True)
    model = AutoModelForSpeechSeq2Seq.from_pretrained(
        model_dir, local_files_only=True, use_safetensors=True, dtype=dtype,
    ).to(device)
    model.eval()
    if device == "cuda":
        progress(backend)
    cue_count = 0
    latest = ""
    partial = srt.with_suffix(".srt.part")
    with torch.inference_mode(), partial.open("w", encoding="utf-8", newline="\n") as output:
        for offset, samples in pcm_chunks(audio, np):
            if samples.any():
                inputs = processor.apply_transcription_request(samples, language=language).to(device, dtype=dtype)
                generated = model.generate(**inputs, return_alignment_logits=True)
                text = processor.decode(generated.sequences, skip_special_tokens=True)
                if any(item.strip() for item in text):
                    alignment = processor.align_word_timestamps(
                        text, generated.alignment_logits, inputs["attention_mask"], language=language,
                        audio_chunk_index=inputs["audio_chunk_index"],
                    )[0]
                    for start, end, latest in subtitle_cues(alignment, offset, len(samples) / RATE):
                        cue_count += 1
                        output.write(f"{cue_count}\n{timestamp(start)} --> {timestamp(end)}\n{latest}\n\n")
            live(round(audio.tell() * 1000 / RATE), cue_count, latest)
    partial.replace(srt)
    return cue_count


def transcribe(model_dir, wav, srt, language=None, *, mode="auto", progress=lambda _: None, live=lambda _: None):
    language = model_language(language)
    with wave.open(str(wav), "rb") as audio:
        if (audio.getframerate(), audio.getnchannels(), audio.getsampwidth()) != (RATE, 1, 2):
            raise ValueError("語音辨識需要 16 kHz 單聲道 PCM WAV")
        total = round(audio.getnframes() * 1000 / RATE)

        def update(done, cues, latest):
            if total:
                live({"stage": "speech", "done": done, "total": total, "cues": cues, "latest": latest})

        srt.unlink(missing_ok=True)
        update(0, 0, "")
        if mode == "cpu":
            progress("cpu-fallback")
            return transcribe_on_device(model_dir, audio, srt, language, "cpu", progress, update)

        progress("probe")
        import torch

        try:
            if backend := select_gpu(torch):
                return transcribe_on_device(model_dir, audio, srt, language, backend, progress, update)
        except (RuntimeError, AssertionError):
            if mode == "gpu":
                raise
        else:
            if mode == "gpu":
                raise RuntimeError("找不到可用的 GPU")
            progress("cpu")
            return transcribe_on_device(model_dir, audio, srt, language, "cpu", progress, update)

        # The GPU traceback must be released before reclaiming the model's memory.
        update(0, 0, "")
        gc.collect()
        try:
            torch.cuda.empty_cache()
        except (RuntimeError, AssertionError):
            pass
        audio.rewind()
        progress("cpu-fallback")
        return transcribe_on_device(model_dir, audio, srt, language, "cpu", progress, update)
