"""Run qwen-asr-probe on a clip cut at the last utterance boundary <= target seconds; print JSON line."""
import sys, subprocess, json, tempfile
binary, clip, target = sys.argv[1], sys.argv[2], float(sys.argv[3])
import os
MODELS = os.environ.get("QWEN_ASR_MODELS", os.path.expanduser("~/models"))
extra = sys.argv[4:]
segs = [l.rstrip("\n").split("\t") for l in open(clip + ".segs.tsv", encoding="utf-8")]
keep = [s for s in segs if float(s[1]) <= target + 0.5]
secs = float(keep[-1][1])
sep = " "
ref = sep.join(s[2] for s in keep)
with tempfile.NamedTemporaryFile("w", suffix=".txt", delete=False, encoding="utf-8") as f:
    f.write(ref)
cmd = [binary, "--model", MODELS + "/Qwen3-ASR-1.7B-Q8_0.gguf",
       "--mmproj", MODELS + "/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf", "--wav", clip + ".wav",
       "--seconds", f"{secs:.2f}", "--ref-file", f.name, *extra]
p = subprocess.run(cmd, capture_output=True, text=True)
import resource
maxrss_kb = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
if p.returncode != 0:
    print(json.dumps({"clip": clip, "target": target, "error": p.stderr[-3000:]}, ensure_ascii=False)); sys.exit(0)
out = json.loads(p.stdout.strip().splitlines()[-1])
out.update({"clip": clip.split("/")[-1], "target": target, "secs": secs, "ref": ref, "args": extra,
            "child_maxrss_mib": maxrss_kb / 1024})
print(json.dumps(out, ensure_ascii=False))
