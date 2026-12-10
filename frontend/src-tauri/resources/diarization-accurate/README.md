# Accurate speaker label models

These files are used by the "Accurate" speaker engine (`src/diarization/accurate.rs`,
the [speakrs](https://crates.io/crates/speakrs) crate, version 0.8.1). The app
offers that engine only on an Nvidia RTX graphics card; the same files serve
its processor mode, which the tests use. They ship inside the installer so the
engine works offline. Together they are about 32 MB.

They come from the Hugging Face repository
[avencera/speakrs-models](https://huggingface.co/avencera/speakrs-models),
revision `38591841aca2fc658a56acc850b19cc95ef7af7e`, licence CC-BY-4.0. The
SHA-256 sums below match that revision's file list.

| File | What it is |
| --- | --- |
| segmentation-3.0.safetensors | Speech and overlap segmentation: pyannote segmentation-3.0 weights |
| wespeaker-multimask-tail.safetensors | Voice embeddings: WeSpeaker ResNet34 (VoxCeleb) weights |
| wespeaker-voxceleb-resnet34.min_num_samples.txt | Shortest audio the embedding model accepts |
| plda_*.npy | VBx clustering parameters (PLDA) from pyannote speaker-diarization-community-1 |

Attribution (CC-BY-4.0): pyannote.audio (pyannote/segmentation-3.0,
pyannote/speaker-diarization-community-1), WeSpeaker (wenet-e2e/wespeaker),
converted by speakrs (avencera, Apache-2.0).

SHA-256:

```
e20c9b012bebd1aabda5a38a127e63a43cf35debdc502715fc143e2fb6bc3c4b  plda_lda.npy
e424c0c352182aa8e0f555dec1f3b30e29a20b9ed6b25d339f112af92e51e36f  plda_mean1.npy
6f6fb708a2037197b5b84ffeaa8f140cb878088fbecd6ab042ad26a7691bd2cf  plda_mean2.npy
d286d48acf99bbc1ed1502fed0a3e361ae5626ce1870c8be9f7397c5e47886c6  plda_mu.npy
1f403ada4969a5897b24912e5c25b81ed446b3a513a90135bef3c5c885992677  plda_phi.npy
d7128c9ed2f28a9781971805131129f077c04f948e2df12e52dcdb99f2b4e5f5  plda_psi.npy
e700b68cb319de3fafb5fa093eb9222c23c447084741f8d3a533640d425510ee  plda_tr.npy
88e7883cf56f679170e162419efddf970f929915281ebce80e351c42b5a7115d  segmentation-3.0.safetensors
b97b090ceebcf10924732ad4552a2d867d76d38dcc1409a13687a6ba71ff1ef3  wespeaker-multimask-tail.safetensors
e4df891c484d7abb985dadf539fa1883a646dab6337af5cae4159c587b7050cc  wespeaker-voxceleb-resnet34.min_num_samples.txt
```
