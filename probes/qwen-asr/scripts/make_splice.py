"""Alternate FLEURS dev utterances from two languages (distinct sentence ids) into one >= N s 16 kHz wav + segs.tsv.
Spliced audio: language switches at utterance boundaries with a speaker change, not real intra-sentence code-switching."""
import csv, sys, subprocess, os
root, out, target, la, lb = sys.argv[1], sys.argv[2], float(sys.argv[3]), sys.argv[4], sys.argv[5]
def rows(lang):
    seen = set()
    for r in csv.reader(open(f"{root}/{lang}/dev.tsv", encoding="utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE):
        p = f"{root}/{lang}/dev/{r[1]}"
        if r[0] in seen or not os.path.exists(p): continue
        seen.add(r[0]); yield r[0], p, r[2]
used, files, segs, cum = set(), [], [], 0.0
its = [rows(la), rows(lb)]
i = 0
while cum < target:
    sid, p, text = next(its[i % 2])
    if sid in used: continue
    used.add(sid)
    d = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", p], capture_output=True, text=True, check=True).stdout)
    files.append(p); segs.append((cum, cum + d, text)); cum += d; i += 1
with open(out + ".list", "w") as f:
    for p in files: f.write(f"file '{p}'\n")
subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", out + ".list", "-ar", "16000", "-ac", "1", out + ".wav"], check=True)
with open(out + ".segs.tsv", "w", encoding="utf-8") as f:
    for a, b, t in segs: f.write(f"{a:.2f}\t{b:.2f}\t{t}\n")
print(out, len(files), round(cum, 1))
