"""Concatenate consecutive ASCEND test utterances of the session with the most mixed-language lines into a >= N s 16 kHz wav + segs.tsv."""
import sys, io, subprocess, collections, wave
import pyarrow.parquet as pq
src, out, target = sys.argv[1], sys.argv[2], float(sys.argv[3])
rows = pq.read_table(src).to_pylist()
mixed = collections.Counter(r["session_id"] for r in rows if r["language"] == "mixed")
sess = mixed.most_common(1)[0][0]
pcm, segs, cum = bytearray(), [], 0.0
for r in rows:
    if r["session_id"] != sess: continue
    with wave.open(io.BytesIO(r["audio"]["bytes"])) as w:
        assert w.getframerate() == 16000 and w.getnchannels() == 1 and w.getsampwidth() == 2
        pcm += w.readframes(w.getnframes()); d = w.getnframes() / 16000
    segs.append((cum, cum + d, r["transcription"], r["language"])); cum += d
    if cum >= target: break
with wave.open(out + ".wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(bytes(pcm))
with open(out + ".segs.tsv", "w", encoding="utf-8") as f:
    for a, b, t, l in segs: f.write(f"{a:.2f}\t{b:.2f}\t{t}\n")
print(out, sess, len(segs), round(cum, 1), collections.Counter(s[3] for s in segs))
