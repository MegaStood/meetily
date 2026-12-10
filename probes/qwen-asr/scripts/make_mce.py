"""Concatenate consecutive MCE (Mixed Cantonese and English) rows into a >= N s 16 kHz wav + segs.tsv."""
import sys, io, subprocess, tempfile, os
import pyarrow.parquet as pq
src, out, target = sys.argv[1], sys.argv[2], float(sys.argv[3])
t = pq.read_table(src)
print(t.schema.names, t.num_rows)
tmp = tempfile.mkdtemp()
files, segs, cum = [], [], 0.0
for i, r in enumerate(t.slice(0, 60).to_pylist()):
    p = os.path.join(tmp, f"{i}.wav")
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", "pipe:0", "-ar", "16000", "-ac", "1", p], input=r["audio"]["bytes"], check=True)
    d = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", p], capture_output=True, text=True, check=True).stdout)
    files.append(p); segs.append((cum, cum + d, r["sentence"])); cum += d
    if cum >= target: break
with open(out + ".list", "w") as f:
    for p in files: f.write(f"file '{p}'\n")
subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", out + ".list", "-ar", "16000", "-ac", "1", out + ".wav"], check=True)
with open(out + ".segs.tsv", "w", encoding="utf-8") as f:
    for a, b, s in segs: f.write(f"{a:.2f}\t{b:.2f}\t{s}\n")
print(out, len(files), round(cum, 1))
