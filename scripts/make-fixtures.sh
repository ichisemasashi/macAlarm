#!/bin/bash
# テスト用の音声ファイルを作る（TEST_SPEC 5 章）。出力: tests/fixtures/
#
# 必要なもの: python3、afconvert（macOS 標準）、lame（brew install lame）。
# unsupported.ogg は、ffmpeg が Ogg Vorbis に対応していれば本物を、なければ Ogg の見かけだけのファイルを作る。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/tests/fixtures"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$OUT"

tone() { # 出力, 秒, サンプルレート
  python3 - "$1" "$2" "$3" <<'EOF'
import math, struct, sys, wave
path, secs, rate = sys.argv[1], float(sys.argv[2]), int(sys.argv[3])
frames = round(secs * rate)
with wave.open(path, "wb") as w:
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(rate)
    w.writeframes(b"".join(
        struct.pack("<h", int(0.5 * 32767 * math.sin(2 * math.pi * 440 * i / rate)))
        for i in range(frames)))
EOF
}

tone "$OUT/tone-1s.wav" 1 44100
tone "$OUT/tone-2.5s.wav" 2.5 44100
tone "$OUT/tone-long.wav" 10 22050

afconvert -f AIFF -d BEI16 "$OUT/tone-1s.wav" "$OUT/tone-1s.aiff"
afconvert -f flac -d flac "$OUT/tone-1s.wav" "$OUT/tone-1s.flac"
afconvert -f m4af -d aac "$OUT/tone-1s.wav" "$OUT/tone-1s-aac.m4a"
afconvert -f m4af -d alac "$OUT/tone-1s.wav" "$OUT/tone-1s-alac.m4a"
lame --quiet "$OUT/tone-1s.wav" "$OUT/tone-1s.mp3"

# 壊れた mp3: 拡張子だけが mp3 で、中身は乱数（毎回同じ内容になるよう、種を固定する）。
python3 -c 'import random,sys; r=random.Random(1); sys.stdout.buffer.write(bytes(r.randrange(256) for _ in range(4096)))' > "$OUT/broken.mp3"
printf 'これは音声ではありません。\n' > "$OUT/not-audio.wav"

if ! { command -v ffmpeg >/dev/null 2>&1 &&
       ffmpeg -loglevel quiet -y -i "$OUT/tone-1s.wav" -c:a libvorbis "$OUT/unsupported.ogg"; }; then
  rm -f "$OUT/unsupported.ogg"
  printf 'OggS\0\2' > "$OUT/unsupported.ogg"
fi

cp "$OUT/tone-1s.wav" "$OUT/日本語 ファイル名.wav"
ls -l "$OUT"
