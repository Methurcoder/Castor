# 3D component license texts

Bundled in `licenses/` of the optional SeeThrough (3D) component
(`prepare-castor-release.py --see-through`). The part models are students
distilled from See-through's outputs; see `docs/PARTS_2_5D.md` for the
checklist. Packaging refuses to run until this folder holds every text below
as a `.txt` file, each copied from its source after review:

- See-through code (Apache-2.0): the repository's `LICENSE`.
- The See-through LayerDiff 3D weights the students learned from
  (CreativeML Open RAIL++-M / Open RAIL-M, as their model cards state),
  including the use restrictions (Attachment A), which carry over to the
  students as derivatives.
- The Marigold depth weights, once a depth student is packaged.
- The caption data set the training pictures came from, when its terms ask
  for a notice.

`REQUIRED` lists the file names packaging checks for.

## Placed (2026-12-13)

Copied unchanged; each is byte-identical to the copy in i-See-through's
`third_party/` at revision `8555cb3be880001cb3c8535cb02bdb3fd1c6dbb0`.

| File | Source |
|---|---|
| `seethrough-Apache-2.0-LICENSE.txt` | `LICENSE` of github.com/shitagaki-lab/see-through at `fc4440db7c076518e313f378e28b1504e9886a95` |
| `seethrough-layerdiff3d-OpenRAIL-LICENSE.txt` | `LICENSE` of huggingface.co/layerdifforg/seethroughv0.0.2_layerdiff3d at `4477e6ce529bc6a141732e1a55a4932176db3b89` (Parts A–C and Attachment A) |
| `seethrough-layerdiff3d-NOTICE.txt` | `NOTICE` of the same revision (the models it derives from) |

Since v1.1.1 the 3D packages are not Release assets: `prepare-castor-release.py
--see-through-hosted` writes them for i-See-through's `castor/` folder on
Hugging Face, and the Release manifest points Setup at one pinned revision.
