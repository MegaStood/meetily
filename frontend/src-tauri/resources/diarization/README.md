# Speaker label models

These files let the app find who spoke when (`src/diarization/`). They ship
inside the installer so speaker labels work offline. Together they are about
8.4 MB.

They are the "balanced" model set of the [polyvoice](https://crates.io/crates/polyvoice)
crate, version 1.0.0. The download addresses and checksums come from its
`src/models/manifest.toml`. polyvoice checks each file's SHA-256 against
that manifest before using it, so a changed file is refused.

| File | What it is | Licence |
| --- | --- | --- |
| powerset_int8.onnx | Speech and overlap segmentation, an INT8 version of pyannote segmentation-3.0 (via sherpa-onnx) | MIT |
| resnet34_int8.onnx | Voice embeddings, an INT8 version of WeSpeaker ResNet34 (VoxCeleb) | CC-BY-4.0 (WeSpeaker pretrained models) |
| plda_*.npy | VBx clustering parameters (PLDA) from pyannote speaker-diarization-community-1 | CC-BY-4.0 |

Attribution for the CC-BY-4.0 files: WeSpeaker (wenet-e2e/wespeaker) and
pyannote.audio (pyannote/speaker-diarization-community-1). These files were
converted by polyvoice (MIT).

SHA-256:

```
e20c9b012bebd1aabda5a38a127e63a43cf35debdc502715fc143e2fb6bc3c4b  plda_lda.npy
e424c0c352182aa8e0f555dec1f3b30e29a20b9ed6b25d339f112af92e51e36f  plda_mean1.npy
6f6fb708a2037197b5b84ffeaa8f140cb878088fbecd6ab042ad26a7691bd2cf  plda_mean2.npy
d286d48acf99bbc1ed1502fed0a3e361ae5626ce1870c8be9f7397c5e47886c6  plda_mu.npy
6ef7cf2f5a23a45b66f440f9a996a4cf5c047b369829af695d50ef18aa0a35e3  plda_phi_computed.npy
90261469714415743f4b8a86ee6b89466db858bde3c5944367cccfb7abd34f14  plda_transform.npy
175896d26f639933cd86906d2dd3e6796eddb23c1f719925a3949052da76183b  powerset_int8.onnx
24b58559fefb2af624a5d371c43ebae891a9a8ca363b2f9e7c31fd8e440a36b3  resnet34_int8.onnx
```
