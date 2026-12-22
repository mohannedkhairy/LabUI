"""Build the hosted model assets from public upstream releases."""
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
from urllib.request import urlopen

from huggingface_hub import snapshot_download


def download(url, target, expected=None):
    with urlopen(url, timeout=120) as response, target.open("wb") as out:
        shutil.copyfileobj(response, out)
    if expected:
        with target.open("rb") as data:
            if hashlib.file_digest(data, "sha256").hexdigest() != expected:
                raise ValueError(f"Unexpected content for {target.name}")


if __name__ == "__main__":
    dest = Path("/models")
    ocr = dest / "rapidocr"
    ocr.mkdir(parents=True)
    release = "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/"
    for path, checksum in [
        ("onnx/PP-OCRv6/det/PP-OCRv6_det_small.onnx", "090f04abcd9d9a7498bc4ebf677e4cb9bdce1fe4197ddb7e529f1ef44e1ff94f"),
        ("onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx", "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884"),
    ]:
        download(release + path, ocr / Path(path).name, checksum)
    # The recognizer embeds its exact ordered character dictionary.
    import onnx
    rec = onnx.load(ocr / "PP-OCRv6_rec_small.onnx")
    chars = next(item.value for item in rec.metadata_props if item.key == "character")
    (ocr / "ppocrv6_dict.txt").write_bytes((chars.rstrip("\n") + "\n").encode())
    if hashlib.sha256((ocr / "ppocrv6_dict.txt").read_bytes()).hexdigest() != "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d":
        raise ValueError("Unexpected OCR dictionary")
    download("https://raw.githubusercontent.com/RapidAI/RapidOCR/main/python/MODEL_LICENSES.md", ocr / "MODEL_LICENSES.md")
    download("https://raw.githubusercontent.com/RapidAI/RapidOCR/main/LICENSE", ocr / "LICENSE")
    repository = "allenai/specter2_base"
    source = snapshot_download(repository, revision="3447645e1def9117997203454fa4495937bfbd83",
        allow_patterns=["*.json", "pytorch_model.bin", "vocab.txt", "README.md", "LICENSE*"])
    specter = dest / "specter2-base-onnx"
    subprocess.run([sys.executable, "/build/export_specter_onnx.py", "--source", source, "--out", str(specter)], check=True)
    for name in ("README.md", "LICENSE", "LICENSE.txt"):
        file = Path(source) / name
        if file.is_file():
            shutil.copy(file, specter / name)
