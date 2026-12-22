"""Build-time export ONLY; never called by the Rust engine or packaged app.

Export the exact SentenceTransformer pooling/normalization contract already
used by JFR, not the RAG Qwen embedding model. Requires existing cached weights.
Outputs go to a caller-selected development model directory.
"""
import argparse
import json
from pathlib import Path

p = argparse.ArgumentParser()
p.add_argument("--source", default="allenai/specter2_base", help="Cached model ID or downloaded snapshot directory")
p.add_argument("--out", type=Path, required=True)
p.add_argument("--extra-site", type=Path, help="Optional scratch site-packages providing onnx (keeps app venv unchanged)")
a = p.parse_args()
if a.extra_site:
    import sys
    sys.path.append(str(a.extra_site))

import numpy as np
import torch
from sentence_transformers import SentenceTransformer

model = SentenceTransformer(a.source, local_files_only=True)
model.eval()
pool = model[1].get_config_dict()
assert pool.get("pooling_mode") == "mean" or (pool.get("pooling_mode_mean_tokens") and not pool.get("pooling_mode_cls_token")), pool


class Encoder(torch.nn.Module):
    def __init__(self, transformer):
        super().__init__()
        self.transformer = transformer

    def forward(self, input_ids, attention_mask, token_type_ids):
        hidden = self.transformer(input_ids=input_ids, attention_mask=attention_mask,
                                  token_type_ids=token_type_ids).last_hidden_state
        mask = attention_mask.unsqueeze(-1).to(hidden.dtype)
        pooled = (hidden * mask).sum(1) / mask.sum(1).clamp(min=1e-9)
        return torch.nn.functional.normalize(pooled, p=2, dim=1)


a.out.mkdir(parents=True, exist_ok=True)
texts = ["Nanobubble stability in saline solutions. Bubble charge and lifetime.",
         "Wettability alteration during oil recovery."]
encoded = model.tokenizer(texts, return_tensors="pt", padding=True, truncation=True,
                          max_length=model.max_seq_length)
wrapper = Encoder(model[0].auto_model if hasattr(model[0], "auto_model") else model[0].model)
with torch.no_grad():
    torch.onnx.export(wrapper, (encoded["input_ids"], encoded["attention_mask"], encoded["token_type_ids"]),
                      str(a.out / "model.onnx"),
                      input_names=["input_ids", "attention_mask", "token_type_ids"],
                      output_names=["embeddings"],
                      dynamic_axes={name: {0: "batch", 1: "sequence"} for name in ["input_ids", "attention_mask", "token_type_ids"]} | {"embeddings": {0: "batch"}},
                      opset_version=17, dynamo=False)
model.tokenizer.save_pretrained(a.out)
config = {"model": "allenai/specter2_base", "dim": 768, "max_length": model.max_seq_length,
          "pooling": "mean", "normalize": True, "source": "SentenceTransformer local cached weights",
          "pooling_config": pool}
(a.out / "embedding.json").write_text(json.dumps(config, indent=2))
expected = model.encode(texts, normalize_embeddings=True)
(a.out / "parity.json").write_text(json.dumps({"texts": texts, "vectors": expected.tolist()}))
import onnxruntime as ort
session = ort.InferenceSession(str(a.out / "model.onnx"), providers=["CPUExecutionProvider"])
actual = session.run(None, {name: value.numpy() for name, value in encoded.items()})[0]
np.testing.assert_allclose(actual, expected, atol=2e-5, rtol=2e-4)
print(json.dumps({"exported": str(a.out), "shape": list(actual.shape),
                  "max_abs_error": float(np.abs(actual - expected).max()), "max_length": model.max_seq_length}))
