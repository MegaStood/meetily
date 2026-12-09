"""Concatenate FLEURS dev utterances (in tsv order) into one 16 kHz wav of >= N s plus reference text."""
import csv, sys, subprocess, os
root, lang, out, target = sys.argv[1], sys.argv[2], sys.argv[3], float(sys.argv[4])
rows = list(csv.reader(open(f"{root}/{lang}/dev.tsv", encoding="utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE))
files, refs, cum, segs, seen = [], [], 0.0, [], set()
for r in rows:
    path = f"{root}/{lang}/dev/{r[1]}"
    if not os.path.exists(path): continue
    if r[0] in seen: continue
    seen.add(r[0])
    d = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path], capture_output=True, text=True, check=True).stdout)
    files.append(path); refs.append(r[2]); segs.append((cum, cum + d, r[2])); cum += d
    if cum >= target: break
lst = out + ".list"
with open(lst, "w") as f:
    for p in files: f.write(f"file '{p}'\n")
subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", lst, "-ar", "16000", "-ac", "1", out + ".wav"], check=True)
with open(out + ".segs.tsv", "w", encoding="utf-8") as f:
    for a, b, t in segs: f.write(f"{a:.2f}\t{b:.2f}\t{t}\n")
print(out, len(files), round(cum, 1))
