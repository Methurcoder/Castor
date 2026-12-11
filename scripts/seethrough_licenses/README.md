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
