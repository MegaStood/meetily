"""Splice colloquial Cantonese (words.hk example sentences, >=3 colloquial markers, no Latin) with FLEURS Mandarin sentences.
Pattern: 2 Cantonese sentences then 1 Mandarin sentence, until >= N s. Writes 16 kHz wav + segs.tsv (with a lang column in .lang.tsv)."""
import sys, os, re, csv, subprocess, tempfile
import pyarrow.parquet as pq
src, fleurs, out, target = sys.argv[1], sys.argv[2], sys.argv[3], float(sys.argv[4])
M = set("嘅咗佢唔喺啲嘢冇係噉咁嚟哋")
t = pq.read_table(src)
texts = t.column("text").to_pylist()
yue = [i for i, s in enumerate(texts) if len(s) >= 10 and sum(c in M for c in s) >= 3
       and s[-1] in "。？！" and not re.search("[A-Za-z]", s)]
cmn, seen = [], set()
for r in csv.reader(open(f"{fleurs}/cmn_hans_cn/dev.tsv", encoding="utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE):
    p = f"{fleurs}/cmn_hans_cn/dev/{r[1]}"
    if r[0] not in seen and os.path.exists(p): seen.add(r[0]); cmn.append((p, r[2]))
cmn = cmn[40:]  # avoid the Mandarin sentences used in earlier clips
tmp = tempfile.mkdtemp()
def dur(p): return float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", p], capture_output=True, text=True, check=True).stdout)
files, segs, cum, yi, ci, k = [], [], 0.0, 0, 0, 0
while cum < target:
    if k % 3 < 2:
        i = yue[yi]; yi += 1
        p = os.path.join(tmp, f"y{i}.wav")
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", "pipe:0", "-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le", p], input=t.slice(i, 1).column("audio").to_pylist()[0]["bytes"], check=True)
        text, lang = texts[i], "yue"
    else:
        src_p, text = cmn[ci]; ci += 1; lang = "cmn"
        p = os.path.join(tmp, f"c{ci}.wav")  # same codec as the Cantonese pieces, or concat garbles audio
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", src_p, "-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le", p], check=True)
    d = dur(p); files.append(p); segs.append((cum, cum + d, text, lang)); cum += d; k += 1
with open(out + ".list", "w") as f:
    for p in files: f.write(f"file '{p}'\n")
subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", out + ".list", "-ar", "16000", "-ac", "1", out + ".wav"], check=True)
with open(out + ".segs.tsv", "w", encoding="utf-8") as f:
    for a, b, s, l in segs: f.write(f"{a:.2f}\t{b:.2f}\t{s}\n")
with open(out + ".lang.tsv", "w", encoding="utf-8") as f:
    for a, b, s, l in segs: f.write(f"{a:.2f}\t{b:.2f}\t{l}\t{s}\n")
print(out, len(segs), round(cum, 1), sum(1 for s in segs if s[3] == "yue"), "yue")
