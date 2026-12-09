import json,sys
for l in sys.stdin:
    d=json.loads(l)
    if 'error' in d: print('ERROR', d['clip'], d['target'], d['error'][-1500:]); continue
    st=d['stats']; print(f"{d['clip']} {d['secs']:.0f}s args={d['args']} lang={d['language']} err={d['error_rate']:.3f} rtf={st['rtf']:.2f} prefill={st['prefill_ms']}ms decode={st['decode_ms']}ms ptok={st['prompt_tokens']} gen={st['generated_tokens']} limit={st['hit_token_limit']} rss={d['child_maxrss_mib']:.0f}MiB")
    if '-v' in sys.argv: print('  HYP', d['text'][:600]); print('  REF', d['ref'][:600]); print('  RAW', d['raw'][:120])
