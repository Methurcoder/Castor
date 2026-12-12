#!/usr/bin/env python3
"""Export the 3D lab's part depth model to Core ML and ONNX (the optional Depth component).

    PartsDepth  (1, 28, 384, 192) -> (1, 23, 384, 192)
                in:  the picture's RGBA 0...1 letterboxed into the body student's frame,
                     then the 24 parts' coarse alpha 0...1 (part models' tag order)
                out: each part's depth 0...1 (0 = near), every part but the body pass's 'head'

Swift builds the input (ArilsPartInference: `PartDecomposer.decompose(...,
keepsDepthInput: true)`, then `PartDepthModel`), as the lab's
`lab/depth_model/prep.py` builds its training inputs. The depth component is
separate from the part models (`parts.json`), so either can be replaced alone;
`depth.json` names the part tags it was trained on and Castor refuses a depth
model whose tags or frame differ from the installed part models.

    python3 export_depth.py --depth-code LAB/lab/depth_model --student-code LAB/distill/train \
        --student LAB/.../body/best.pt --depth LAB/lab/depth_model/runs/RUN/best.pt \
        --out NEW_FOLDER [--precision fp32|fp16] [--fixed baselines.npz] [--untrained]

--fixed adds the lab's per-part medians (`baselines.npz`, `median`) as the
component's fixed depths. --untrained exports the network as built from the
student without loading --depth (wiring checks only; never ship it).
Requires torch, coremltools>=8, numpy, onnx; onnxruntime to compare.
"""

from __future__ import annotations

import argparse
import datetime
import json
import pathlib
import shutil
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from export_coreml import (BODY_TAGS, HEAD_TAGS, compile_model, convert, export_onnx,  # noqa: E402
                           patch_coremltools_int_cast, sha256)

TAGS = BODY_TAGS + HEAD_TAGS
DEPTH_TAGS = [t for t in TAGS if t != "head"]
SHAPE = (1, 4 + len(TAGS), 384, 192)


def depth_network(depth_code: pathlib.Path, student_code: pathlib.Path, student: pathlib.Path,
                  weights: pathlib.Path | None):
    import torch

    sys.path.insert(0, str(student_code))
    sys.path.insert(0, str(depth_code))
    import model as depth_model  # noqa: E402  (the lab's lab/depth_model/model.py)

    if depth_model.TAGS != TAGS or depth_model.DEPTH_TAGS != DEPTH_TAGS:
        raise SystemExit("the lab's depth model uses other part names or another order; update export_depth.py")
    net = depth_model.PartDepthNet(student_path=str(student))
    if weights is not None:
        state = torch.load(weights, map_location="cpu", weights_only=False)
        net.load_state_dict(state.get("model", state) if isinstance(state, dict) else state)
    return net.eval()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--depth-code", type=pathlib.Path, required=True, help="folder with the lab's model.py")
    parser.add_argument("--student-code", type=pathlib.Path, required=True, help="folder with student_model.py")
    parser.add_argument("--student", type=pathlib.Path, required=True, help="body student checkpoint the model grows from")
    parser.add_argument("--depth", type=pathlib.Path, help="trained depth checkpoint (best.pt)")
    parser.add_argument("--untrained", action="store_true", help="export without --depth (wiring checks only)")
    parser.add_argument("--fixed", type=pathlib.Path, help="baselines.npz with per-part medians")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new output folder")
    parser.add_argument("--precision", choices=["fp32", "fp16"], default="fp32")
    parser.add_argument("--version", default=datetime.date.today().strftime("%Y.%m.%d"))
    parser.add_argument("--no-onnx", action="store_true", help="skip the Windows .onnx file")
    args = parser.parse_args()
    if (args.depth is None) == (not args.untrained):
        raise SystemExit("pass --depth CHECKPOINT, or --untrained for a wiring check")

    out = args.out.resolve()
    if out.exists():
        raise SystemExit(f"{out} exists; choose a new folder")
    fixed = None
    if args.fixed:
        median = np.load(args.fixed)["median"]
        if len(median) != len(DEPTH_TAGS):
            raise SystemExit(f"{args.fixed}: {len(median)} medians for {len(DEPTH_TAGS)} parts")
        fixed = {tag: round(float(v), 4) for tag, v in zip(DEPTH_TAGS, median)}
    patch_coremltools_int_cast()
    net = depth_network(args.depth_code, args.student_code, args.student, args.depth)

    work = out.parent / (out.name + ".partial")
    if work.exists():
        shutil.rmtree(work)
    packages = work / "packages"
    packages.mkdir(parents=True)
    package = packages / "PartsDepth.mlpackage"
    convert(net, SHAPE, "x", "depth", args.precision).save(str(package))
    compile_model(package, work)
    if not args.no_onnx:
        export_onnx(net, SHAPE, "x", "depth", work / "PartsDepth.onnx")
        # The same input through ONNX Runtime and Core ML.
        import coremltools as ct
        import onnxruntime as ort

        x = np.random.default_rng(0).random(SHAPE, dtype=np.float32)
        reference = ort.InferenceSession(str(work / "PartsDepth.onnx"), providers=["CPUExecutionProvider"]).run(None, {"x": x})[0]
        predicted = ct.models.MLModel(str(package), compute_units=ct.ComputeUnit.CPU_AND_GPU).predict({"x": x})["depth"]
        print(f"PartsDepth: largest |Δ| Core ML vs ONNX {np.abs(predicted.reshape(reference.shape) - reference).max():.5f}")
    shutil.rmtree(packages)

    description = {
        "format": 1,
        "name": "CastorDepth",
        "version": args.version + ("-untrained" if args.untrained else ""),
        "precision": args.precision,
        "model": "PartsDepth.mlmodelc",
        "onnx": "PartsDepth.onnx",
        "input": "x",
        "output": "depth",
        "height": SHAPE[2],
        "width": SHAPE[3],
        "inputTags": TAGS,
        "depthTags": DEPTH_TAGS,
        "sources": {"student": sha256(args.student), **({"depth": sha256(args.depth)} if args.depth else {})},
    }
    if fixed:
        description["fixed"] = fixed
    (work / "depth.json").write_text(json.dumps(description, indent=1) + "\n", encoding="utf-8")
    work.rename(out)
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
