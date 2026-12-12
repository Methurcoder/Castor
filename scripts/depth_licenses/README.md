# 3D depth component license texts

Bundled in `licenses/` of the optional Depth component
(`prepare-castor-release.py --depth`). The depth model is a student
distilled from See-through's Marigold depth (`layerdifforg/seethroughv0.0.1_marigold`),
grown from the body part student; see `docs/PARTS_2_5D.md`. Packaging refuses
to run until this folder holds every text listed in `REQUIRED`, each copied
from its source after review:

- The See-through Marigold weights' license (CreativeML Open RAIL++-M, as the
  model card states), including the use restrictions, which carry over to the
  student as a derivative.
- See-through code (Apache-2.0).
