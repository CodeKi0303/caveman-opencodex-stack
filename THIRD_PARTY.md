# Third-party components

The [MIT license](LICENSE) covers this project's original software. Upstream projects retain their own licenses and notices. This independent project does not supply model-service access rights.

## Version 2

The portable Windows package includes the Microsoft Edge WebView2 SDK components from [Microsoft.Web.WebView2 1.0.4370.26](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.4370.26). The [license](licenses/WebView2/LICENSE.txt) and [notices](licenses/WebView2/NOTICE.txt) accompany the package. The separate OpenCodex dashboard process uses the installed WebView2 Runtime. The Rust control panel and bridge operate independently of that runtime.

The server image includes Node.js, Bun, OpenCodex, Caveman and the Pod's Codex CLI. The full Quick Setup ZIP also includes the unmodified OpenAI Codex platform archives for x64 Windows and Linux. These retain their bundled notices. Host CLI updates are independent of the server image.

| Component | Packaged version and source | Upstream text |
| --- | --- | --- |
| OpenCodex | [@bitkyc08/opencodex 2.100.22](https://www.npmjs.com/package/@bitkyc08/opencodex/v/2.100.22) | [MIT](licenses/v2/OpenCodex-2.100.22/LICENSE) |
| Caveman CLI | [@caveman-ai/cli 5.1.0](https://www.npmjs.com/package/@caveman-ai/cli/v/5.1.0) | [Apache 2.0](licenses/v2/Caveman-CLI-5.1.0/LICENSE) and [NOTICE](licenses/v2/Caveman-CLI-5.1.0/NOTICE) |
| Caveman binaries | [bin-v5.1.0 release](https://github.com/JuliusBrussee/caveman/releases/tag/bin-v5.1.0) | [Licensing guide](licenses/Caveman-bin-v5.1.0/LICENSING.md), [notices](licenses/Caveman-bin-v5.1.0/NOTICE), [binary manifest](licenses/Caveman-bin-v5.1.0/bin-manifest.json) and extracted Go dependency notices in the same directory |
| Pod Codex CLI | [@openai/codex 0.177.3](https://github.com/openai/codex/tree/rust-v0.177.3) | [Apache 2.0](licenses/v2/Codex-0.177.3/LICENSE) and [NOTICE](licenses/v2/Codex-0.177.3/NOTICE) |
| Device Codex CLI | [@openai/codex 0.177.4](https://github.com/openai/codex/tree/rust-v0.177.4) | [Apache 2.0](licenses/v2/Codex-0.177.4/LICENSE) and [NOTICE](licenses/v2/Codex-0.177.4/NOTICE) |
| Bun | [1.4.4](https://github.com/oven-sh/bun/tree/bun-v1.4.4) | [MIT and linked components, including WebKit and JavaScriptCore](licenses/v2/Bun-1.4.4/LICENSE.md) |
| Node.js | [24.22.3](https://github.com/nodejs/node/tree/v24.22.3) | [Node.js and bundled components](licenses/v2/Node-24.22.3/LICENSE) |

The server's npm dependency versions and integrity hashes are in `packaging/server/package-lock.json`. Notices shipped inside installed npm packages remain with those packages under `/app/node_modules`. The container's Debian system packages carry their own copyright files under `/usr/share/doc`.

The Linux management tool, server supervisor, gateway, local bridge and Windows applications use Rust libraries pinned by `Cargo.lock`. The [Rust dependency index](licenses/v2/RUST.md) lists versions, publisher-declared licenses and copies of the license files shipped in the crate archives. It includes build-time and platform-specific packages across the workspace. The index flags packages whose published archives lack top-level license text.

Keep the license directory, this file and the project license together in release bundles. Inside the image, corresponding files are under `/app/licenses`, `/app/THIRD_PARTY.md` and `/app/LICENSE`. If an upstream version changes, refresh that version's notices and the dependency index before packaging.
