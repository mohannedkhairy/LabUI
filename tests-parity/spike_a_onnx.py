"""Spike A (docs/DESKTOP_APP_PLAN.md §5/§10.3a): verify the OFFICIAL docling
ONNX layout export (docling-project/docling-layout-heron-onnx) end-to-end.

Part 1 — raw I/O contract (what the Rust `ort` implementation must reproduce):
  render a real PDF page -> 640x640 bilinear resize, RAW uint8 NCHW
  (rescale+normalize baked into the graph) -> session.run with
  inputs {images: (N,3,640,640) u8, orig_target_sizes: (N,2) i64 [w,h]}
  -> outputs [labels, boxes, scores] (300 RT-DETR queries, filter by score)
  in ORIGINAL page coordinates.

Part 2 — parity: docling DocumentConverter with the torch engine (default)
  vs the ONNX engine on the same pages; compare per-label layout counts and
  extracted text volume.

Run (scratch venv has onnxruntime; project venv supplies docling/torch):
  PYTHONPATH=submission_strategy/.venv/lib/python3.12/site-packages \
      /tmp/opencode/spike-a-venv/bin/python tests-parity/spike_a_onnx.py \
      --pdf <path> [--pages 3]
"""
import argparse
import json
import time
from pathlib import Path

import numpy as np
import pymupdf
from PIL import Image

MODEL_DIR = Path(__file__).resolve().parent.parent / ".data/desktop-spike/models/layout-heron-onnx"


def part1_raw_contract(pdf: str, page_no: int = 0):
    import onnxruntime as ort

    doc = pymupdf.open(pdf)
    page = doc[page_no]
    pix = page.get_pixmap(matrix=pymupdf.Matrix(2, 2))  # ~144 DPI
    img = Image.frombytes("RGB", (pix.width, pix.height), pix.samples)
    print(f"[part1] page {page_no}: rendered {img.width}x{img.height}")

    # Preprocessor contract from preprocessor_config.json + model I/O:
    # resize 640x640 bilinear (resample=2), RAW uint8 NCHW (the graph bakes
    # rescale+normalize; session input type is tensor(uint8)).
    resized = img.resize((640, 640), Image.BILINEAR)
    arr = np.asarray(resized, dtype=np.uint8).transpose(2, 0, 1)[None]  # NCHW, 0-255
    orig_sizes = np.array([[img.width, img.height]], dtype=np.int64)

    sess = ort.InferenceSession(str(MODEL_DIR / "model.onnx"), providers=["CPUExecutionProvider"])
    print("[part1] inputs:", [(i.name, i.shape, i.type) for i in sess.get_inputs()])
    print("[part1] outputs:", [(o.name, o.shape, o.type) for o in sess.get_outputs()])
    t0 = time.time()
    labels, boxes, scores = sess.run(None, {"images": arr, "orig_target_sizes": orig_sizes})[:3]
    dt = time.time() - t0

    cfg = json.loads((MODEL_DIR / "config.json").read_text())
    id2label = {int(k): v for k, v in cfg.get("id2label", {}).items()}
    print(f"[part1] inference {dt:.2f}s; {len(labels[0])} detections")
    for lab, box, sc in sorted(zip(labels[0], boxes[0], scores[0]), key=lambda x: -x[2])[:12]:
        name = id2label.get(int(lab), str(lab))
        print(f"  {name:20s} score={sc:.3f} box=[{box[0]:.0f},{box[1]:.0f},{box[2]:.0f},{box[3]:.0f}]")
    return dt


def part2_docling_parity(pdf: str, pages: int):
    from docling.datamodel.base_models import InputFormat
    from docling.datamodel.pipeline_options import PdfPipelineOptions
    from docling.datamodel.object_detection_engine_options import (
        OnnxRuntimeObjectDetectionEngineOptions,
    )
    from docling.document_converter import DocumentConverter, PdfFormatOption
    from docling.pipeline.standard_pdf_pipeline import StandardPdfPipeline

    def convert(engine: str):
        opts = PdfPipelineOptions()
        opts.do_ocr = False
        opts.do_table_structure = False
        if engine == "onnx":
            opts.layout_options.engine_options = OnnxRuntimeObjectDetectionEngineOptions()
            opts.layout_options.model_spec.repo_id = "docling-project/docling-layout-heron-onnx"
        conv = DocumentConverter(
            format_options={InputFormat.PDF: PdfFormatOption(pipeline_options=opts)}
        )
        t0 = time.time()
        res = conv.convert(pdf, page_range=(1, pages))
        dt = time.time() - t0
        d = res.document
        counts = {}
        for item, _level in d.iterate_items():
            label = getattr(item, "label", type(item).__name__)
            counts[str(label)] = counts.get(str(label), 0) + 1
        text = d.export_to_markdown()
        return counts, len(text), dt

    torch_counts, torch_len, torch_dt = convert("torch")
    onnx_counts, onnx_len, onnx_dt = convert("onnx")
    print(f"[part2] torch: {torch_dt:.1f}s, {torch_len} chars, items={torch_counts}")
    print(f"[part2] onnx:  {onnx_dt:.1f}s, {onnx_len} chars, items={onnx_counts}")
    keys = sorted(set(torch_counts) | set(onnx_counts))
    diffs = {k: (torch_counts.get(k, 0), onnx_counts.get(k, 0)) for k in keys
             if torch_counts.get(k, 0) != onnx_counts.get(k, 0)}
    print("[part2] label-count diffs (torch, onnx):", diffs if diffs else "NONE")
    ratio = onnx_len / torch_len if torch_len else 0
    print(f"[part2] text volume ratio onnx/torch: {ratio:.3f}")
    print("[part2] VERDICT:", "CLOSE PARITY" if not diffs and 0.9 <= ratio <= 1.1 else "REVIEW NEEDED")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--pdf", required=True)
    ap.add_argument("--pages", type=int, default=3)
    ap.add_argument("--skip-part2", action="store_true")
    args = ap.parse_args()
    part1_raw_contract(args.pdf)
    if not args.skip_part2:
        part2_docling_parity(args.pdf, args.pages)


if __name__ == "__main__":
    main()