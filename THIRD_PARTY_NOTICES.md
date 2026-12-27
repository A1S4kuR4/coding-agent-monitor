# Third-party notices

Coding Agent Monitor is licensed under the MIT License in `LICENSE`. It uses
third-party open-source software under each component's own license. This file
ships with the Windows installers (`resources` in `src-tauri/tauri.conf.json`)
and covers everything the application actually distributes.

Since v0.3 the application does **not** bundle, download, or execute any
external `ccusage` executable. The ccusage collection sources are vendored into
the repository and compiled into the single product executable; their
provenance is machine-auditable via
`src-tauri/vendor/ccusage/UPSTREAM.toml`, `PATCHES.md`, `MANIFEST.sha256`, and
`src-tauri/vendor/ccusage/pricing/pricing-manifest.json`. The full generated
dependency license inventory (all 270 packages in the Rust dependency graph,
none blocked) is `docs/V0.5.6_LICENSE_INVENTORY.md`; the lock files
(`pnpm-lock.yaml`, `src-tauri/Cargo.lock`) are the authoritative version
record.

## ccusage — vendored collection engine

The Rust collection sources are vendored from ccusage release `v20.0.20`
(commit `bd7f89b469aee5635fb2e6722dd6d70f2d113ac1`, tree
`0acb7f0e9451a3094739a0caff0875ad035432e5`), under the MIT License. The
vendored copy carries its own `LICENSE` file
(`src-tauri/vendor/ccusage/LICENSE`).

Copyright (c) 2025 ryoppippi

Source: <https://github.com/ccusage/ccusage/tree/bd7f89b469aee5635fb2e6722dd6d70f2d113ac1>

The vendored sources include downstream patches maintained by this project
(see `src-tauri/vendor/ccusage/patches/` and `PATCHES.md`). They are not part
of upstream ccusage releases.

## Antigravity adapter — downstream port (not officially supported)

Support for the Antigravity agent is a port of ccusage pull request 1487
(head `c58c1b3aab2eacc82add250c8229bb6192e4489b`, tree
`c489445deffa68bcf863ed97ca29dce948c40509`, fork
`sambitcreate/ccusage`), manually maintained by the Coding Agent Monitor
maintainers onto the split-adapter v20.0.20 architecture. The pull request was
closed unmerged upstream: **Antigravity support is NOT an official ccusage
feature**, and this project makes no claim of upstream endorsement or
official support. The fork at the pinned commit retains the same MIT License.

Copyright (c) 2025 ryoppippi

Source: <https://github.com/sambitcreate/ccusage/tree/c58c1b3aab2eacc82add250c8229bb6192e4489b>

The two offline snapshots include CAM-maintained rate and matching changes.
See the patch list in the vendored manifest and the provider references and
scope in `docs/V0.5.6_PRICING_AUDIT.md`.

## LiteLLM pricing snapshot

An offline pricing table refreshed from LiteLLM commit
`2dccc0dc79143043889bfaf2a9ecb315e5b197e8`
(`model_prices_and_context_window.json`, source SHA-256
`29906a2b1e9eca5b591bc6b30013fb57e298677cf5c77f29144a7846928dc46d`) is
embedded in the product. Keys removed upstream are retained from the earlier
`1a183efaa1a2108aed7e1bed8d445d93bd1aa60d` snapshot for historical
logs; the exact merged digest is in `pricing/pricing-manifest.json`.
Content outside LiteLLM's enterprise directory is
distributed under the MIT License.

Copyright (c) 2023 Berri AI

Source: <https://github.com/BerriAI/litellm/tree/2dccc0dc79143043889bfaf2a9ecb315e5b197e8>

## models.dev pricing snapshot

The models.dev-derived pricing table shipped with ccusage v20.0.20 was
refreshed from ccusage commit `60377f71a96b185be209ef8ad1d7725944a6486a`
(`models-dev-pricing.json`, source SHA-256
`37ea6f07834a43a88873bc22835f13b3fe53cd1c6fd51f383e0545a025d56173`).
Older keys missing from the refresh, including CAM's Antigravity alias, remain
for historical records. The table is distributed under the MIT License.

Copyright (c) 2025 models.dev

Source: <https://github.com/ccusage/ccusage/blob/60377f71a96b185be209ef8ad1d7725944a6486a/rust/crates/ccusage-core/src/models-dev-pricing.json>

## Additional offline rates maintained by CAM

Patch 0004 adds text-token reference rates reviewed on 2026-12-20 from
[OpenAI](https://developers.openai.com/api/docs/models/gpt-6.3-astra) and
[Google](https://aistudio.google.com/docs/pricing). CAM maintains the
[Antigravity](https://antigravity.google/docs/models/) model ID mappings.
These additions are recorded separately from both upstream snapshots in
`pricing/pricing-manifest.json`.

## JavaScript dependencies shipped in the product

The Windows frontend uses these runtime packages under the MIT license.

| Package | License |
| --- | --- |
| react | MIT |
| react-dom | MIT |
| scheduler | MIT |
| @tauri-apps/api | MIT |

Development-only npm dependencies (build tooling, test runners, linters) are
not bundled into the application.

### React, React DOM and scheduler

MIT License

Copyright (c) Meta Platforms, Inc. and affiliates.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

### Tauri JavaScript API

MIT License

Copyright (c) 2017 - Present Tauri Apps Contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Rust dependencies shipped in the product

The product dependency versions are recorded in `src-tauri/Cargo.lock`.
The Windows inventory (`docs/V0.5.6_LICENSE_INVENTORY.md`) includes 270
registry and vendored packages, including build dependencies. The inventory
lists versions, sources, license expressions and notice requirements.
No packages were blocked by the project's license policy.

## Fonts, icons, and other assets

Application icons under `src-tauri/icons/` are original assets of this
project. No third-party fonts are bundled. The `LICENSE` and this notices file
are the only document resources shipped inside the installers.

## MIT License text for the components above

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Trademarks

Claude and Anthropic are trademarks of Anthropic PBC. OpenAI and Codex are
trademarks of OpenAI, L.L.C. Other names may be trademarks of their respective
owners. Coding Agent Monitor is an independent project and is not affiliated
with, endorsed by, or sponsored by those companies. Product names are used only
to describe compatibility.
