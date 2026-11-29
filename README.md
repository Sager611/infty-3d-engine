# infty

Analytic Rust + WebGPU ray queries: instanced geometry, closest points and heightmap relief, no ray marching.

**Live demo:** <https://sager611.github.io/infty-3d-engine/> (needs a WebGPU browser). WASD moves, drag looks, wheel sets speed, F frames, R resets.

| Detail view, zoom to the finest level | Leaf relief | Brick relief on a Goursat surface |
| --- | --- | --- |
| ![Zooming from a whole sphere into ever finer grid levels](media/zoom.gif) | ![Orbiting a leaf with displaced veins and serrated edge](media/leaf.gif) | ![Orbiting a brick Goursat surface, then a close-up of its edge](media/bricks.gif) |

![How one pixel gets its color: rasterization, ray marching, accelerated marching, direct ray query](media/approaches.svg)

## Develop

```sh
bun install
bun run build:wasm && bun run build:web
bun run dev   # http://127.0.0.1:4173
./check       # format, lint, tests
```

## Credits

Code: [MIT](LICENSE). Textures and relief keep their own licenses (CC0, CC BY 4.0); sources and changes: [materials](src/material/REFERENCES.md), [leaf](src/heightfield/REFERENCES.md).

## Changelog

| When | Who | What | Why |
| --- | --- | --- | --- |
| 2026-11-27 | Assistant | Created README with demo link and credits | Public repo and demo |
| 2026-11-27 | User | Licensed code under MIT | Public reuse |
| 2026-11-29 | User | Added showcase GIFs and a pixel-query diagram | Show the demo at a glance |
