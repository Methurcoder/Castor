#!/usr/bin/env python3
"""Export the part decomposer (the 3D lab's iGPU engine) to Core ML.

Three networks come out, plus the description Swift reads (`parts.json`):

    PartsBody     RGBA in 0...1, (1,4,384,192) -> 13 body parts, (1,13*4,384,192)
    PartsHead     RGBA in 0...1, (1,4,192,192) -> 11 head parts, (1,11*4,192,192)
    PartsRefiner  12 channels, (1,12,256,256)  -> refined RGBA tile, (1,4,256,256)

Each is written twice: `.mlmodelc` (Core ML, the Mac) and `.onnx` (ONNX Runtime,
Windows), with the same input and output names and shapes.

The two students were distilled from See-through's part layers; the refiner
sharpens one part at a time in 256 px tiles. Everything around the networks
(canvas, head crop, tiles, colour from the picture) lives in Swift
(ArilsPartInference), mirroring the lab's `igpu.py`.

The checkpoints and the network code stay in the lab; pass their paths. The
weights are never committed. The output folder is what Castor reads (and what
the optional 3D component of Castor Setup ships):

    python3 export_coreml.py --student-code LAB/distill/train \
        --body LAB/.../body/best.pt --head LAB/.../head/best.pt \
        --refiner-code PROTO --refiner PROTO/weights/refiner.pt \
        --out NEW_FOLDER [--precision fp32|fp16] [--onnx BODY.onnx HEAD.onnx REFINER.onnx]

With --onnx, each Core ML model is compared with the lab's ONNX export on
one input (largest difference printed). Requires torch, coremltools>=8,
numpy, onnx; onnxruntime only for --onnx.
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys

import numpy as np

BODY_TAGS = ["front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear",
             "bottomwear", "legwear", "footwear", "tail", "wings", "objects"]
HEAD_TAGS = ["headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears",
             "earwear", "nose", "mouth"]
# Back to front. The body pass's 'head' overlaps the face parts and starts hidden.
DRAW_ORDER = ["wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck",
              "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite",
              "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects"]


def sha256(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def patch_coremltools_int_cast():
    """coremltools' `int` op rejects a one-element array that tracing leaves
    behind in shape arithmetic; treat it as the scalar it is."""
    from coremltools.converters.mil import Builder as mb
    from coremltools.converters.mil.frontend.torch import ops

    original = ops._cast

    def cast(context, node, dtype, dtype_name):
        x = context[node.inputs[0]]
        if x.val is not None and np.ndim(x.val) > 0 and np.size(x.val) == 1:
            context.add(mb.const(val=dtype(np.asarray(x.val).reshape(())), name=node.name))
            return
        return original(context, node, dtype, dtype_name)

    ops._cast = cast


def students(code: pathlib.Path, body: pathlib.Path, head: pathlib.Path):
    import torch
    from torch import nn

    sys.path.insert(0, str(code))
    from student_model import make_body_student, make_head_student  # noqa: E402

    class Flat(nn.Module):
        """(1, K, 4, H, W) -> (1, K*4, H, W): rank 4 for the Swift tensor walk."""

        def __init__(self, net):
            super().__init__()
            self.net = net

        def forward(self, src):
            return self.net(src).flatten(1, 2)

    out = []
    for make, path in ((make_body_student, body), (make_head_student, head)):
        net = make().eval()
        net.load_state_dict(torch.load(path, map_location="cpu", weights_only=False)["model"])
        out.append(Flat(net).eval())
    return out


def refiner(code: pathlib.Path, weights: pathlib.Path):
    import torch

    sys.path.insert(0, str(code))
    from seethrough_refiner import GuidedSpatialRefinerNet  # noqa: E402
    from tiled_refiner import TiledRefinerExportModule  # noqa: E402

    net = GuidedSpatialRefinerNet(in_ch=16, base_ch=48).eval()
    net.load_state_dict(torch.load(weights, map_location="cpu", weights_only=True)["state_dict"])
    return TiledRefinerExportModule(net).eval()


def convert(module, shape, input_name, output_name, precision):
    import coremltools as ct
    import torch

    example = torch.rand(*shape)
    traced = torch.jit.trace(module, example)
    return ct.convert(
        traced,
        inputs=[ct.TensorType(name=input_name, shape=example.shape)],
        outputs=[ct.TensorType(name=output_name)],
        convert_to="mlprogram",
        compute_precision=ct.precision.FLOAT16 if precision == "fp16" else ct.precision.FLOAT32,
        minimum_deployment_target=ct.target.macOS14,
    )


def export_onnx(module, shape, input_name, output_name, path: pathlib.Path):
    import torch

    torch.onnx.export(module, torch.zeros(*shape), str(path), opset_version=17, input_names=[input_name],
                      output_names=[output_name], do_constant_folding=True, dynamo=False)


def compile_model(package: pathlib.Path, out: pathlib.Path) -> pathlib.Path:
    compiled = out / (package.stem + ".mlmodelc")
    if compiled.exists():
        shutil.rmtree(compiled)
    subprocess.run(["xcrun", "coremlcompiler", "compile", str(package), str(out)], check=True,
                   stdout=subprocess.DEVNULL)
    return compiled


def compare_onnx(package: pathlib.Path, onnx_path: pathlib.Path, shape, input_name, output_name):
    import coremltools as ct
    import onnxruntime as ort

    x = np.random.default_rng(0).random(shape, dtype=np.float32)
    reference = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"]).run(None, {input_name: x})[0]
    model = ct.models.MLModel(str(package), compute_units=ct.ComputeUnit.CPU_AND_GPU)
    predicted = model.predict({input_name: x})[output_name]
    predicted = predicted.reshape(reference.shape)
    print(f"{package.stem}: largest |Δ| vs ONNX {np.abs(predicted - reference).max():.5f}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--student-code", type=pathlib.Path, required=True, help="folder with student_model.py")
    parser.add_argument("--body", type=pathlib.Path, required=True, help="body student checkpoint (best.pt)")
    parser.add_argument("--head", type=pathlib.Path, required=True, help="head student checkpoint (best.pt)")
    parser.add_argument("--refiner-code", type=pathlib.Path, required=True,
                        help="folder with seethrough_refiner.py and tiled_refiner.py")
    parser.add_argument("--refiner", type=pathlib.Path, required=True, help="refiner checkpoint")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new output folder")
    parser.add_argument("--precision", choices=["fp32", "fp16"], default="fp32")
    parser.add_argument("--version", default=datetime.date.today().strftime("%Y.%m.%d"))
    parser.add_argument("--no-onnx", action="store_true", help="skip the Windows .onnx files")
    parser.add_argument("--onnx", nargs=3, type=pathlib.Path, metavar=("BODY", "HEAD", "REFINER"))
    args = parser.parse_args()

    out = args.out.resolve()
    if out.exists():
        raise SystemExit(f"{out} exists; choose a new folder")
    patch_coremltools_int_cast()
    body, head = students(args.student_code, args.body, args.head)
    refine = refiner(args.refiner_code, args.refiner)

    work = out.parent / (out.name + ".partial")
    if work.exists():
        shutil.rmtree(work)
    packages = work / "packages"
    packages.mkdir(parents=True)
    specs = [
        ("PartsBody", body, (1, 4, 384, 192), "src", "layers"),
        ("PartsHead", head, (1, 4, 192, 192), "src", "layers"),
        ("PartsRefiner", refine, (1, 12, 256, 256), "tile_in", "rgba_out"),
    ]
    for (name, module, shape, input_name, output_name), onnx_path in zip(specs, args.onnx or [None] * 3):
        package = packages / f"{name}.mlpackage"
        convert(module, shape, input_name, output_name, args.precision).save(str(package))
        compile_model(package, work)
        if not args.no_onnx:
            export_onnx(module, shape, input_name, output_name, work / f"{name}.onnx")
        if onnx_path:
            compare_onnx(package, onnx_path, shape, input_name, output_name)
    shutil.rmtree(packages)

    description = {
        "format": 1,
        "name": "CastorSeeThrough",
        "version": args.version,
        "precision": args.precision,
        "canvasLongSide": 1024,
        "canvasMultiple": 64,
        "body": {"model": "PartsBody.mlmodelc", "onnx": "PartsBody.onnx", "input": "src", "output": "layers",
                 "height": 384, "width": 192, "tags": BODY_TAGS},
        "head": {"model": "PartsHead.mlmodelc", "onnx": "PartsHead.onnx", "input": "src", "output": "layers",
                 "height": 192, "width": 192, "tags": HEAD_TAGS, "cropThreshold": 15 / 255},
        "refiner": {"model": "PartsRefiner.mlmodelc", "onnx": "PartsRefiner.onnx", "input": "tile_in",
                    "output": "rgba_out", "tile": 256, "overlap": 32, "factor": 4.0, "cull": 0.005},
        "drawOrder": DRAW_ORDER,
        "sources": {
            "body": sha256(args.body), "head": sha256(args.head), "refiner": sha256(args.refiner),
        },
    }
    (work / "parts.json").write_text(json.dumps(description, indent=1) + "\n", encoding="utf-8")
    work.rename(out)
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
