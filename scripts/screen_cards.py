#!/usr/bin/env python3
"""擷取畫面文字，產生供人工確認的獨立翻譯草稿。"""
import csv
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from urllib.parse import urlparse

RATE = 1
PROCESS_FLAGS = getattr(subprocess, 'CREATE_NO_WINDOW', 0)
PROMPT = '將每筆畫面英文翻譯成自然的繁體中文。只回傳 JSON 物件，鍵為原 ID，值為譯文；不得新增、遺漏或合併項目。保留原意，不要解釋。\n'


def digest(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for part in iter(lambda: f.read(1024 * 1024), b''):
            h.update(part)
    return h.hexdigest()


def atomic(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile('w', encoding='utf-8', newline='\n', dir=path.parent, delete=False) as f:
        name = f.name
        f.write(data)
    os.replace(name, path)


def norm(text):
    return ' '.join(re.findall(r'[^\W_]+', text.casefold(), re.UNICODE))


def seconds(s):
    h, m, rest = s.replace(',', '.').split(':')
    return int(h) * 3600 + int(m) * 60 + float(rest)


def read_srt(path):
    text = Path(path).read_text(encoding='utf-8-sig').replace('\r', '')
    result = []
    for block in re.split(r'\n\s*\n', text.strip()):
        lines = block.splitlines()
        for i, line in enumerate(lines):
            match = re.search(r'(\d\d:\d\d:\d\d[,.]\d+)\s*-->\s*(\d\d:\d\d:\d\d[,.]\d+)', line)
            if match:
                result.append((seconds(match[1]), seconds(match[2]), norm(' '.join(lines[i + 1:]))))
                break
    if text.strip() and not result:
        raise ValueError('無法讀取字幕時間碼')
    if not result:
        raise ValueError('字幕檔空白或沒有可讀字幕')
    return result


def frame_lines(path):
    groups = {}
    with path.open(encoding='utf-8', newline='') as f:
        reader = csv.DictReader(f, delimiter='\t', quoting=csv.QUOTE_NONE)
        if not reader.fieldnames or not set(('level', 'page_num', 'block_num', 'par_num', 'line_num', 'left', 'top', 'width', 'height', 'conf', 'text')).issubset(reader.fieldnames):
            raise ValueError(f'OCR 快取格式錯誤：{path.name}')
        rows = list(reader)
        if not rows or not any(row.get('level') == '1' for row in rows) or any(None in row for row in rows):
            raise ValueError(f'OCR 快取不完整：{path.name}')
        for row in rows:
            try:
                word = row['text'].strip()
                confidence = float(row['conf'])
                if not word:
                    continue
                key = tuple(row[x] for x in ('page_num', 'block_num', 'par_num', 'line_num'))
                groups.setdefault(key, []).append((int(row['left']), int(row['top']), int(row['width']), int(row['height']), word, confidence))
            except (ValueError, KeyError, TypeError):
                continue
    lines = []
    for words in groups.values():
        words.sort()
        x = min(w[0] for w in words); y = min(w[1] for w in words)
        right = max(w[0] + w[2] for w in words); bottom = max(w[1] + w[3] for w in words)
        text = ' '.join(w[4] for w in words)
        if len(norm(text).replace(' ', '')) >= 3:
            confidence = sum(w[5] for w in words) / len(words)
            enough = len(words) >= 2 or sum(ch.isalpha() for ch in text) >= 4
            lines.append((text, [x, y, right - x, bottom - y], confidence >= 83 and enough))
    return lines


def candidates(paths, subtitles, duration):
    tracks = []
    previous = []
    for frame in paths:
        current = []
        t = int(frame.stem) - 1
        lines = frame_lines(frame)
        for text, box, quality in lines:
            n = norm(text)
            found = None
            for track in previous:
                if track['last'] == t - 1 and track['normalized'] == n and abs(track['box'][0] - box[0]) <= 24 and abs(track['box'][1] - box[1]) <= 24:
                    found = track
                    break
            if found:
                found['last'] = t
                found['samples'].append(frame.stem)
                found['quality'] = found['quality'] and quality
                found['dense'] = found['dense'] or len(lines) >= 8
                current.append(found)
            else:
                track = {'source': text, 'normalized': n, 'box': box, 'start': t, 'last': t, 'samples': [frame.stem], 'quality': quality, 'dense': len(lines) >= 8}
                tracks.append(track)
                current.append(track)
        previous = current
    for track in tracks:
        track['end'] = min(duration, track['last'] + 1)
        track['status'] = 'candidate'
        if len(track['source'].split()) == 1:
            track['status'] = 'filtered_single_word'
        elif not track.pop('quality'):
            track['status'] = 'filtered_low_confidence'
        elif track['dense']:
            track['status'] = 'filtered_dense_layout'
        elif len(track['samples']) < 2:
            track['status'] = 'filtered_unstable'
        elif len(track['samples']) >= max(10, duration * .3):
            track['status'] = 'filtered_persistent_watermark'
        elif any(a < track['end'] and b > track['start'] and s and (track['normalized'] in s or s in track['normalized']) for a, b, s in subtitles):
            track['status'] = 'filtered_subtitle_duplicate'
        track.pop('quality', None)
        del track['last']
        del track['dense']
    return tracks


def timestamp(value):
    ms = max(0, round(value * 1000)); h, ms = divmod(ms, 3600000); m, ms = divmod(ms, 60000); s, ms = divmod(ms, 1000)
    return f'{h:02}:{m:02}:{s:02},{ms:03}'


def valid_translation(value):
    return isinstance(value, str) and bool(re.search(r'[\u3400-\u9fff]', value)) and '\n' not in value and '\r' not in value and '<' not in value and '>' not in value and len(value) <= 500


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise ValueError('不允許模型端點重新導向')


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError('模型回覆的 ID 重複')
        result[key] = value
    return result


def translate(items, endpoint, model, cache):
    cache.mkdir(parents=True, exist_ok=True)

    def payload_for(batch):
        return {str(item['id']): item['source'] for item in batch}

    def path_for(payload):
        key = hashlib.sha256(json.dumps([endpoint, model, PROMPT, payload], ensure_ascii=False, sort_keys=True).encode()).hexdigest()
        return cache / (key + '.json')

    def valid(translated, payload):
        return isinstance(translated, dict) and set(translated) == set(payload) and all(valid_translation(translated[k]) and re.findall(r'\d+', payload[k]) == re.findall(r'\d+', translated[k]) for k in payload)

    def cached(batch):
        payload = payload_for(batch)
        path = path_for(payload)
        if path.exists():
            try:
                result = json.loads(path.read_text(encoding='utf-8'), object_pairs_hook=unique_object)
                if valid(result, payload):
                    return result
            except (OSError, ValueError, TypeError):
                pass
        if len(batch) < 2:
            return None
        middle = len(batch) // 2
        left, right = cached(batch[:middle]), cached(batch[middle:])
        if left is None or right is None:
            return None
        result = {**left, **right}
        if not path.exists():
            atomic(path, json.dumps(result, ensure_ascii=False, indent=2))
        return result

    def run(batch):
        payload = payload_for(batch)
        path = path_for(payload)
        try:
            translated = cached(batch)
            if translated is None:
                body = json.dumps({'model': model, 'messages': [{'role': 'user', 'content': PROMPT + json.dumps(payload, ensure_ascii=False)}], 'temperature': 0}, ensure_ascii=False).encode()
                url = endpoint.rstrip('/')
                if not url.endswith('/chat/completions'):
                    url += '/chat/completions'
                request = urllib.request.Request(url, data=body, headers={'Content-Type': 'application/json'})
                opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
                with opener.open(request, timeout=180) as response:
                    content = json.load(response)['choices'][0]['message']['content'].strip()
                content = re.sub(r'^```(?:json)?\s*|\s*```$', '', content)
                translated = json.loads(content, object_pairs_hook=unique_object)
                if not valid(translated, payload):
                    raise ValueError('模型回覆含空白、無效譯文或 ID 不符')
                if not path.exists():
                    atomic(path, json.dumps(translated, ensure_ascii=False, indent=2))
            for item in batch:
                item['translation'] = translated[str(item['id'])]
                item['status'] = 'draft_needs_review'
        except (OSError, ValueError, KeyError, IndexError, TypeError) as exc:
            if len(batch) > 1:
                middle = len(batch) // 2
                run(batch[:middle])
                run(batch[middle:])
                if all(item['status'] == 'draft_needs_review' for item in batch) and not path.exists():
                    atomic(path, json.dumps({str(item['id']): item['translation'] for item in batch}, ensure_ascii=False, indent=2))
                return
            batch[0]['status'] = 'translation_failed'
            batch[0]['error'] = str(exc)

    for offset in range(0, len(items), 12):
        run(items[offset:offset + 12])


def main():
    if len(sys.argv) != 7:
        raise ValueError('用法：screen_cards.py VIDEO BASE OUT ENDPOINT MODEL CACHE')
    video, base, out, endpoint, model, cache = sys.argv[1:]
    video, base, out, cache = map(Path, (video, base, out, cache))
    if out.resolve() in (video.resolve().parent, base.resolve().parent):
        # Output names are fixed; protect input even when the directory is shared.
        if any((out / name).resolve() in (video.resolve(), base.resolve()) for name in ('fn.zh-TW.srt', 'cards.json')):
            raise ValueError('輸出不可覆寫輸入')
    if any((out / name).exists() for name in ('fn.zh-TW.srt', 'cards.json')):
        raise ValueError('輸出已存在，請使用新的輸出目錄')
    subtitles = read_srt(base)
    duration = float(subprocess.check_output(['ffprobe', '-v', 'error', '-show_entries', 'format=duration', '-of', 'default=noprint_wrappers=1:nokey=1', str(video)], text=True, creationflags=PROCESS_FLAGS).strip())
    if duration <= 0:
        raise ValueError('影片長度無效')
    parsed_endpoint = urlparse(endpoint)
    if parsed_endpoint.scheme not in ('http', 'https') or parsed_endpoint.username or parsed_endpoint.password or parsed_endpoint.query or parsed_endpoint.fragment or parsed_endpoint.hostname not in ('localhost', '127.0.0.1', '::1'):
        raise ValueError('模型端點必須是本機位址')
    version = subprocess.check_output(['tesseract', '--version'], text=True, stderr=subprocess.DEVNULL, creationflags=PROCESS_FLAGS).splitlines()[0]
    expected = int(duration + .999999)
    source = {'video_sha256': digest(video), 'fps': 1, 'width': 960,
              'lang': os.environ.get('SCREEN_CARDS_LANG', 'eng'), 'psm': 11,
              'tesseract': version, 'frames': expected}
    manifest = cache / 'source.json'
    if manifest.exists():
        existing = json.loads(manifest.read_text(encoding='utf-8'))
        # The extractor records its actual count; allow the one-frame rounding
        # difference caused by the container duration and frame time base.
        if any(existing.get(k) != v for k, v in source.items() if k != 'frames') or not isinstance(existing.get('frames'), int) or abs(existing['frames'] - expected) > 1 or existing['frames'] < 1:
            raise ValueError('快取來源或辨識設定不同，請使用新的快取目錄')
        expected = existing['frames']
        source = existing
    elif cache.exists() and any(not (p.is_dir() and p.name.startswith('.frames-')) for p in cache.iterdir()):
        raise ValueError('快取缺少來源指紋，請使用新的快取目錄')
    else:
        cache.mkdir(parents=True, exist_ok=True)
        # A terminated extraction stays in its private directory and is never trusted.
        with tempfile.TemporaryDirectory(prefix='.frames-', dir=cache) as temp:
            temp = Path(temp)
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-y', '-i', str(video), '-map', '0:v:0', '-vf', 'fps=1:start_time=0,scale=960:-2', '-q:v', '3', str(temp / '%08d.jpg')], check=True, creationflags=PROCESS_FLAGS)
            generated = sorted(temp.glob('*.jpg'))
            expected = len(generated)
            if not expected or [p.name for p in generated] != [f'{i:08}.jpg' for i in range(1, expected + 1)]:
                raise ValueError('影片取樣結果不完整')
            frames = cache / 'frames'
            if frames.exists():
                raise ValueError('畫面快取已存在，避免覆蓋')
            source['frames'] = expected
            atomic(manifest, json.dumps(source, ensure_ascii=False, indent=2))
            os.replace(temp, frames)
    frames = cache / 'frames'; ocr = cache / 'ocr'
    frames.mkdir(parents=True, exist_ok=True); ocr.mkdir(parents=True, exist_ok=True)
    missing = [i for i in range(1, expected + 1) if not (ocr / f'{i:08}.tsv').exists()]
    if any(not (frames / f'{i:08}.jpg').exists() for i in missing):
        with tempfile.TemporaryDirectory(prefix='.frames-', dir=cache) as temp:
            temp = Path(temp)
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-y', '-i', str(video), '-map', '0:v:0', '-vf', 'fps=1:start_time=0,scale=960:-2', '-q:v', '3', str(temp / '%08d.jpg')], check=True, creationflags=PROCESS_FLAGS)
            for i in missing:
                target = frames / f'{i:08}.jpg'
                if not target.exists():
                    source_frame = temp / target.name
                    if not source_frame.exists():
                        raise ValueError(f'缺少取樣畫面 {i}')
                    shutil.move(str(source_frame), str(target))
    def recognize(i):
        frame = frames / f'{i:08}.jpg'; target = ocr / f'{i:08}.tsv'
        if not frame.exists():
            raise ValueError(f'缺少取樣畫面 {i}')
        tmp = ocr / f'{i:08}.tmp.tsv'
        try:
            env = dict(os.environ, OMP_THREAD_LIMIT='1')
            # Tesseract reads Windows environment paths through the local code page.
            cwd = env.get('TESSDATA_PREFIX') if os.name == 'nt' else None
            if cwd:
                env['TESSDATA_PREFIX'] = '.'
            # Pass image bytes through stdin so OCR works with Unicode paths.
            with frame.open('rb') as image, tmp.open('wb') as output:
                subprocess.run(['tesseract', 'stdin', 'stdout', '-l', source['lang'], '--psm', '11', '-c', 'tessedit_create_tsv=1'], check=True, env=env, cwd=cwd, stdin=image, stdout=output, stderr=subprocess.DEVNULL, creationflags=PROCESS_FLAGS)
            os.replace(tmp, target)
        finally:
            tmp.unlink(missing_ok=True)
    with ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(recognize, missing))
    tracks = candidates([ocr / f'{i:08}.tsv' for i in range(1, expected + 1)], subtitles, duration)
    for i, item in enumerate(tracks, 1):
        item['id'] = i
    translate([item for item in tracks if item['status'] == 'candidate'], endpoint, model, cache / 'translations')
    report = {'status': 'needs_review', 'source': source, 'base_sha256': digest(base), 'model': model, 'prompt_sha256': hashlib.sha256(PROMPT.encode()).hexdigest(), 'settings': {'fps': RATE, 'scale': '960:-2', 'ocr_psm': 11, 'batch_size': 12, 'temperature': 0}, 'script_sha256': digest(__file__), 'duration': duration, 'sample_rate_fps': RATE, 'candidates': tracks}
    # Split at every boundary so simultaneous text shares one subtitle cue.
    accepted = [item for item in tracks if item['status'] == 'draft_needs_review']
    boundaries = sorted({t for item in accepted for t in (item['start'], item['end'])})
    segments = []
    for a, b in zip(boundaries, boundaries[1:]):
        text = '\n'.join(item['translation'] for item in accepted if item['start'] < b and item['end'] > a)
        if text:
            if segments and segments[-1][1] == a and segments[-1][2] == text:
                segments[-1] = (segments[-1][0], b, text)
            else:
                segments.append((a, b, text))
    srt = [f"{i}\n{timestamp(a)} --> {timestamp(b)}\n{text}\n" for i, (a, b, text) in enumerate(segments, 1)]
    atomic(out / 'cards.json', json.dumps(report, ensure_ascii=False, indent=2) + '\n')
    atomic(out / 'fn.zh-TW.srt', '\n'.join(srt))
    print(f"畫面文字 {len(tracks)} 筆，草稿 {len(srt)} 筆，須人工確認；其餘原因見 cards.json")
    if any(item['status'] == 'translation_failed' for item in tracks):
        return 1
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        print(f'字卡處理失敗：{exc}', file=sys.stderr)
        sys.exit(1)
