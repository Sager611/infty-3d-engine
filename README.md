# infty

Analytic Rust + WebGPU ray queries: instanced geometry, closest points and heightmap relief, no ray marching.

**Live demo:** <https://sager611.github.io/infty-3d-engine/> (needs a WebGPU browser). WASD moves, drag looks, wheel sets speed, F frames, R resets.

| Detail view, zoom to the limit | 4,096 morphing Goursat surfaces |
| --- | --- |
| ![Zooming from a sphere on the floor, pausing as it fills the view, down to the camera's closest distance](media/zoom.gif) | ![Flying through 4,096 Goursat surfaces that each morph out of step, then circling one and closing in on a leg](media/goursats.gif) |
| **Leaf relief, to the limit** | **Brick ball, to the pores** |
| ![Orbiting a standing leaf, diving into its vein network, then pulling back out](media/leaf.gif) | ![Orbiting a brick ball, then diving head-on into one whole brick's pores](media/ball.gif) |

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
| 2026-11-29 | User | Closer zooms, Goursat crowd, brick ball; paper-style diagram | Show limits and scale |
| 2026-11-29 | User | Head-on brick, spaced Goursats, zoom-ins end at the limit | Realistic close-ups |
| 2026-11-29 | User | Zoom pause, Goursat fly-through, leaf pull-back | Show scale and change |
| 2026-11-30 | User | Slower out-of-step Goursat pulses; orbit and leg close-up | Calmer, show detail |
