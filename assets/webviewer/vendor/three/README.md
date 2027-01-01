# Vendored three.js

These files are a subset of [three.js](https://threejs.org) r188 (npm
`three@0.188.0`), used offline by the exported model web viewer so it runs
with no network and no build step.

- Source: `https://registry.npmjs.org/three/-/three-0.188.0.tgz`
- Registry SHA-1 of that tarball: `879daea3c8c4236dc03ad440dc9cb06702d70b43`
- Licence: MIT, Copyright 2010-2026 Three.js Authors. The `@license`
  header is kept in each file.

The registry tarball was checksum-verified before these files were taken
from it. This is the integrity anchor: it proves the bytes here are the
published release, against a source outside any one exported page. The
export itself ships these bytes with nothing that tries to certify them
from inside, since any self-check a shared page carries can be edited
along with the bytes it guards.

The layout mirrors three.js's own (`build/`, `examples/jsm/`). The files
are not edited here. An exported page carries them inside itself as
base64 (see `rustydemon/src/preview/web_page.rs`), and its boot script
loads them as in-memory modules, giving the relative imports between
them names in the page's import map.

## Files and their SHA-256

    39285d39d35cc2200d6f702a4ecdd72289ee905fdc47efee823b3b254221e25d  build/three.module.js
    d1b39908842386771ba74ea324af1e0e9778f9c3667a95fb2e4bef07038519a7  build/three.core.js
    717f702725ebd3b22b5af22f89695b6389b4e0d9c8b5c30ac2a1031f1ed4a671  examples/jsm/loaders/GLTFLoader.js
    fd5a27dce7880979e264b79395d35f123a86835a9ef5b90dc5b4db697abc40c6  examples/jsm/utils/BufferGeometryUtils.js
    b1632a703206c3d830de9fcbe515696770d04b71a15ee6b50afa6d2c3298c86f  examples/jsm/utils/SkeletonUtils.js

`three.module.js` re-exports `three.core.js`, which holds the engine.
`GLTFLoader.js` imports `BufferGeometryUtils.js` and `SkeletonUtils.js`;
all resolve `three` through the page's import map. None of the five fetch
anything over the network. A test fails if an update adds a relative
import the page does not name.

## Updating

Take the same four paths from a newer `three-<version>.tgz`, verify the
tarball against the registry SHA, refresh the hashes above, and check the
viewer still loads a rigged `.glb`.
