"""Rescore probe JSONL: convert ref and hyp to Simplified (OpenCC t2s) before mixed WER/CER, so script choice
isn't counted as error. Also reports the hypothesis script (share of chars that change under t2s) and English-word ratio."""
import json, sys, re
import opencc
t2s = opencc.OpenCC("t2s")
def toks(s):
    out = []
    for w in re.findall(r"[㐀-鿿]|[a-z0-9']+", s.lower()):
        w = w.strip("'")
        if w: out.append(w)
    return out
def ed(a, b):
    prev = list(range(len(b) + 1))
    for i, x in enumerate(a):
        cur = [i + 1]
        for j, y in enumerate(b):
            cur.append(min(prev[j] + (x != y), prev[j + 1] + 1, cur[j] + 1))
        prev = cur
    return prev[-1]
def lat(s): return len(re.findall(r"[A-Za-z]+", s))
MK = set("嘅咗佢唔喺啲嘢冇係噉咁嚟哋")
def mk(s): return sum(c in MK for c in s)
for l in sys.stdin:
    d = json.loads(l)
    if "error" in d: print("ERROR", d["clip"], d["target"]); continue
    r, h = toks(t2s.convert(d["ref"])), toks(t2s.convert(d["text"]))
    er = ed(r, h) / max(1, len(r))
    cjk = [c for c in d["text"] if "一" <= c <= "鿿"]
    trad = sum(1 for c in cjk if t2s.convert(c) != c) / max(1, len(cjk))
    lang = (d["args"][d["args"].index("--language") + 1] if "--language" in d["args"] else "auto") + ("+ctx" if "--context" in d["args"] else "")
    st = d["stats"]
    print(f"{d['clip']:15s} {d['secs']:5.0f}s {lang:9s} det={str(d['language']):10s} err={er*100:5.1f}% raw_err={d['error_rate']*100:5.1f}% en_words hyp/ref={lat(d['text'])}/{lat(d['ref'])} yue_markers hyp/ref={mk(d['text'])}/{mk(d['ref'])} trad={trad:.2f} rtf={st['rtf']:.2f} gen={st['generated_tokens']} cap={st['hit_token_limit']}")
    if "-v" in sys.argv: print("   HYP", d["text"][:300]); print("   REF", d["ref"][:300])
