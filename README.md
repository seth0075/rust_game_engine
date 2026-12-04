# Rust game engine

A minimal starting point for a game engine. The Cargo workspace contains:

- `crates/engine`: the `rust_game_engine` public facade.
- `crates/engine_core`: entity identities, resources, events, and timing.
- `crates/engine_platform`: input state and platform event handling.
- `crates/engine_render`: camera and viewport calculations.
- `crates/engine_assets`: shared asset lifecycle types.
- `crates/engine_ui`: UI geometry and layout primitives.
- `crates/engine_world`: grid mathematics.
- `crates/engine_runtime`: the remaining engine implementation.
- `crates/engine_audio` and `crates/engine_debug`: audio and debugging tools.
- `crates/engine_gameplay`, `crates/engine_save`, `crates/engine_modding`,
  and `crates/engine_scripting`: gameplay and extension systems.
- `crates/gameplay`: compatibility facade for those gameplay systems.
- `crates/engine_editor` and `crates/sandbox`: development executables.
- `benchmarks` and `assets`: production workloads and shared sample assets.

The geometry renderer, sprite renderer, and shaders currently live in
`crates/engine_runtime/src/graphics` and `crates/engine_runtime/src/sprite`.

The sandbox draws a colored triangle, a rotating rectangle, and two sprites
over a blue-gray background. Game features have not been added yet.

### Crate boundaries

`rust_game_engine` and `gameplay` re-export the same implementation types as
before, so existing imports continue to work. `engine_gameplay` can also be
used directly without the save, modding, or scripting crates.

The split is not yet complete: the ECS world and scheduler, window, GPU
renderer, asset manager, UI framework, and most world systems still live in
`engine_runtime`. `World` has engine-specific inherent methods for objects,
movement, UI, and other features, and asset loaders reference render and world
types. Moving these requires untangling those dependencies; no empty
placeholder crates have been added.

## Development setup

On Windows, install the stable Rust toolchain using
[rustup](https://rustup.rs/), and install Visual Studio Build Tools with the
Desktop development with C++ workload and a Windows SDK. The Rust installation
includes Cargo, rustfmt, and Clippy by default. In VS Code, install the
recommended rust-analyzer extension. Restart VS Code and terminals after
installing Rust so they pick up the updated PATH.

On Linux, controller support also requires `pkg-config` and the libudev
development headers. The audio backend also requires ALSA development headers
(for example, `pkg-config`, `libudev-dev`, and `libasound2-dev` on Debian
or Ubuntu), in addition to the system dependencies required by winit.

From the project directory:

```powershell
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p sandbox
cargo build --workspace --release
```

VS Code formats Rust files on save and uses Clippy for rust-analyzer checks.

The workspace defines development and release profiles using Cargo's standard
optimization and debug-information settings. `cargo run` uses the development
profile; add `--release` to use the release profile.

## Production checks and profiling

The CI workflow runs formatting, Clippy, workspace tests, and sandbox asset
validation on Windows, Linux, and macOS. Run the same checks from the workspace
root:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -p sandbox --locked -- --validate-assets
```

The headless asset check loads the sandbox's startup assets, bundled dialogue,
scenes and their prefabs, the example Tiled map, item sprite regions and
placeable prefabs, and checks recipe and processing item references. It accepts
an optional configuration path after `--validate-assets`. It is not a general
validator for arbitrary games or a complete packaging pipeline.

To compare repeatable, synthetic CPU workloads and allocation traffic:

```powershell
cargo bench -p gameplay --bench production --locked
```

The benchmark covers 10,000-entity ECS updates and spatial queries, plus
pathfinding on an 80-by-80 grid. It reports allocation calls and requested
bytes across each measured run, not live or peak memory. Results vary with the
machine and are not GPU timings. System profiling can be enabled using
`Schedule::set_profiling`; rendering statistics measure CPU-side work and draw
calls, not GPU frame times. GPU-dependent tests remain opt-in, and CI does not
replace testing graphical behavior on actual devices.

Use the checked-in lockfile with `--locked` for consistent dependency
resolution, for example `cargo build --workspace --release --locked`. This
alone does not guarantee bit-for-bit reproducible binaries or bundle assets.

## Configuration and logging

The sandbox uses `EngineConfig::default()` when no file is supplied. To load a
TOML file instead, for example:

```toml
asset_root = "assets"

[window]
title = "Rust Game Engine"
width = 1280
height = 720
mode = "windowed"
```

Save it as `engine.toml` and run `cargo run -p sandbox -- engine.toml`. Missing
fields use their defaults, while unknown fields, invalid TOML, and unreadable
files produce errors. The default asset root is `assets`. Relative asset paths
are resolved from the process's working directory, not the configuration file's
directory. The sandbox loads `sprites.toml` and `sprites.png` from this asset
root; if you change `asset_root`, include those two example files there.

Window dimensions are initial client-area dimensions in logical pixels; the
operating system may adjust them. The title and dimensions have the defaults
shown above and may be configured independently. Run `cargo run -p sandbox`
from a graphical desktop session, and close the window to stop the event loop.

The window `mode` can be `windowed` (default), `fullscreen` (fills the
monitor without changing its video mode), or `borderless_windowed` (an
undecorated window). The configured size is the initial client size; a window
manager may adjust it when modes change.

For runtime control, create `Engine::new(config)` on the main thread and use
`engine.window_handle()` before calling `engine.run_application(app)`. A cloned
`WindowHandle` can be passed to the application or sent to another thread:
`set_mode(WindowMode::Fullscreen)` queues a mode
request, and `state()` returns the latest snapshot (or `None` before window
creation or after exit). The snapshot tracks physical client size, DPI scale,
focus, minimized state, and the last requested mode; `logical_size()` converts
the current size using the current scale factor. Minimized state is `None`
where the platform cannot determine it. A resize may temporarily report zero
dimensions; DPI changes use the OS-suggested size. No window-mode keyboard
shortcuts are installed by the engine or sandbox.

## Application lifecycle

Implement `Application` to provide `initialize`, `update`, `fixed_update`,
`render`, and `shutdown` callbacks; all have default implementations. The
engine creates the window before initialization and runs callbacks on the
event-loop thread. Frames are scheduled at approximately 60 Hz. All callbacks
pause while the window is known to be minimized. On platforms where minimized
state is unavailable, frames continue.

After successful initialization, shutdown runs exactly once, including when an
update or the event loop fails. If initialization fails, shutdown is not
called; application-owned resources should use Rust's normal drop behavior.
Callback errors are returned to the caller, including a shutdown error alongside
an earlier failure. The sandbox demonstrates the interface; `Engine::run()`
and `rust_game_engine::run(config)` remain available for an empty application.

## Graphics fundamentals

- The **CPU** runs application code and records graphics commands. The
  **GPU** executes those commands, often processing many pixels in parallel.
- A **vertex** describes a point (often with attributes such as color or
  texture coordinates). Three vertices form a **triangle**, the basic shape
  used to build most rendered geometry.
- A **vertex shader** transforms vertices; a **fragment shader** determines
  the color of the fragments that can become pixels.
- A **graphics pipeline** combines shaders and fixed settings such as the
  triangle format and blending rules. A **GPU buffer** stores data such as
  vertices for the GPU to read.
- After vertex processing, normalized device coordinates describe positions
  in a standardized space: x and y range from -1 to 1 across the visible
  area, and wgpu's depth range is 0 to 1.

The geometry renderer uses these concepts to draw the sandbox's first shapes.

## GPU initialization and presentation

The engine creates a wgpu instance and window surface, selects a compatible
adapter, and requests a device and command queue before application
initialization. On each window redraw, it acquires a surface texture, creates
a view, records a render pass that clears it, submits the commands, and
presents the texture. The clear color is currently fixed in the engine.

The surface is reconfigured for nonzero physical window sizes. Zero-sized
windows skip presentation until restored. Lost or outdated surfaces are
reconfigured; a timeout skips that frame. Out-of-memory and other surface
errors are returned to the caller. A compatible GPU/driver and graphical
desktop session are required; adapter and initialization failures are reported.
The application builds a scene before redraw is requested; the engine retains
the latest completed scene for redraws, including those caused by the OS.

To try it, run `cargo run -p sandbox`. A colored triangle, rotating rectangle,
and two pixel-art sprites should appear with crisp nearest-neighbor filtering.
Use the arrow keys to move the rectangle, A/D to change its width, and W/S to
change its height. Press C to toggle the 320×180 camera demo; in camera mode,
the arrow keys move the camera and Z/X zoom in/out. The built-in triangle is
also part of the world and moves with the camera. Resize, minimize, and restore
the window: the shapes should remain visible. In camera mode, a small green
screen-space bar stays in place while the camera moves. Close the window to
stop the sandbox. Press T in camera mode to toggle the tilemap demo, and L to
show or hide its gem layer. Press M in camera mode to load and toggle the
bundled Tiled JSON example; its flower tiles appear to the right of the origin.
Press O in camera mode to toggle two sprites orbiting with a rotating parent.
Press P in camera mode to toggle higher-resolution rendering and compare the
moving edges with the original pixel-perfect mode. Press B in camera mode to
show the controllable gem, move it with WASD, and hold Shift to run. Press B
again to hide it. The arrow keys still move the camera. While the gem is
enabled, WASD no longer resizes the rectangle.

## Geometry and shaders

The engine embeds `geometry.wgsl` at compile time. Its vertex shader transforms
each position and passes along its color; its fragment shader outputs the
interpolated color. A render pipeline connects those shaders to the surface
format and the Rust `Vertex` layout. `bytemuck` converts the explicitly laid
out vertex and matrix data to bytes for GPU buffers.

The triangle uses three hardcoded vertices. The rectangle uses four vertices
and six indices: the indices reuse the shared corners to draw two triangles.
Each shape has its own uniform-buffer binding. Without a camera the triangle's
matrix is the identity; the rectangle's matrix scales, rotates about its center,
and translates it. The engine uploads the rectangle's matrix when rendering, so
changes made by the application appear at runtime.

Implement `Application::render_scene` to request geometry. Its scene starts
empty every frame and currently supports **one** built-in triangle and **one**
rectangle; a second `draw_rectangle` replaces the first. It also supports
multiple sprites, described below. Existing `render` and
`render_with_input` implementations continue to work through the default
callback. When overriding `render_scene`, call any older callback yourself if
you still need its behavior.

```rust
use rust_game_engine::{Application, ApplicationResult, Input, Rectangle, RenderScene, Time};

struct Demo;

impl Application for Demo {
    fn render_scene(
        &mut self,
        _time: &mut Time,
        _input: &mut Input,
        _alpha: f64,
        scene: &mut RenderScene,
    ) -> ApplicationResult {
        scene.draw_triangle();
        scene.draw_rectangle(Rectangle {
            position: [0.5, 0.0], // Center, in normalized device coordinates.
            size: [0.5, 0.7],
            rotation: 0.3, // Counterclockwise radians.
        })?;
        Ok(())
    }
}
```

Coordinates range from -1 to 1 across each window axis, with y increasing
upward. Size is measured on the same axes; position and rotation must be
finite and each dimension must be finite and positive. The axes stretch to
the window's aspect ratio, so a square in these coordinates may not look
square in pixels. Updating rectangle values in your application and submitting
them in the next callback changes the displayed shape. Custom shaders and
arbitrary meshes are not yet exposed through the scene API.

These are the original coordinates used when no camera is supplied. With a
camera, rectangle and sprite coordinates instead refer to world units.
The built-in triangle's normalized vertices are scaled by half the virtual
resolution into world units, so it retains its initial appearance at zoom 1.

## Textures and sprites

`Texture::load_png(path)` reads a PNG and decodes it into RGBA pixels.
Textures are shared cheaply when cloned; the engine uploads each shared image
to the GPU when it is first drawn. Images are sampled as sRGB color with
straight alpha. Sprites blend over the existing scene in the order submitted,
after the triangle and rectangle.

`Sprite::new(texture)` uses the whole image. Set its position, size, origin,
rotation, scale, flips, tint, opacity, filter, and optional pixel region before
calling `scene.draw_sprite(sprite)?` in each `render_scene` callback. Position
and size use normalized device coordinates without a camera, or world units
with a camera. The origin is
the pivot in local coordinates: `[0, 0]` is bottom-left, `[0.5, 0.5]` is the
center, and `[1, 1]` is top-right. Position specifies where that pivot appears;
rotation is counterclockwise in radians, and scale is applied before rotation.
Flips mirror the image without changing its pivot. Tint is a linear RGB
multiplier and opacity multiplies the PNG's alpha; both use values from 0 to 1.
Size and scale must be finite and positive, and transforms must be finite.

For sprite sheets, `Atlas::load` reads TOML metadata and resolves the image
path relative to the metadata file. Regions are pixel rectangles measured
from the image's top-left; they may have different sizes:

```toml
image = "sprites.png"

[regions.flower]
x = 0
y = 0
width = 16
height = 16
```

For example, load once and reuse the resulting sprite each frame:

```rust
use rust_game_engine::{Atlas, RenderScene, Sprite, SpriteError, TextureFilter};

fn make_sprite() -> Result<Sprite, SpriteError> {
    let atlas = Atlas::load("assets/sprites.toml")?;
    let mut sprite = Sprite::new(atlas.texture().clone());
    sprite.region = atlas.region("flower")?;
    sprite.position = [0.0, 0.0];
    sprite.size = [0.4, 0.5];
    sprite.filter = TextureFilter::Linear;
    Ok(sprite)
}

fn draw(scene: &mut RenderScene, sprite: &Sprite) -> Result<(), SpriteError> {
    scene.draw_sprite(sprite.clone())
}
```

Nearest-neighbor filtering is the default for crisp pixel art; linear is
optional. UVs are derived from the region's pixel edges and clamped to its
outer pixel centers when sampling, preventing linear filtering from pulling
colors from an adjacent atlas cell. If an atlas contains padding, specify the
interior image region rather than the padding. This renderer uses no mipmaps;
if mipmaps are introduced later, they will need separately padded atlas levels.
PNG, metadata, missing-region, invalid-region, and invalid-sprite errors are
returned explicitly. A texture too large for the GPU is reported on rendering.
An optional hardware-dependent pixel test can be run with
`cargo test -p rust_game_engine gpu_renders_rgba_blending_flips_and_isolated_linear_atlas_regions -- --ignored`.

## 2D coordinates and cameras

The engine re-exports `glam::Vec2` and `Mat4`; `Bounds2` represents an
axis-aligned rectangle in world coordinates. Use `Vec2::lerp` for vector
interpolation and the existing `interpolate` helper for scalar `f64` values.
World x increases right and y increases up. The camera looks at its world-space
center with an orthographic projection; at zoom 1, one world unit is one
virtual pixel. Zoom 2 shows half as much of the world.

To opt into camera rendering, create a camera once and submit it in every
`render_scene` callback, alongside world-space sprites and rectangles:

```rust
use rust_game_engine::{Application, ApplicationResult, Camera2d, Input, RenderScene, Sprite, Time};

struct CameraDemo {
    camera: Camera2d,
    sprite: Sprite,
}

impl Application for CameraDemo {
    fn render_scene(
        &mut self,
        _time: &mut Time,
        _input: &mut Input,
        _alpha: f64,
        scene: &mut RenderScene,
    ) -> ApplicationResult {
        scene.set_camera(self.camera.clone());
        scene.draw_sprite(self.sprite.clone())?;
        Ok(())
    }
}

// For example, construct the camera with Camera2d::new([320, 180])?.
```

`set_position`, `set_zoom`, and `follow` move the camera; `follow_smooth`
uses a per-second responsiveness and a delta in seconds for frame-rate
independent smoothing. `set_bounds(Some(Bounds2::new(min, max)?))` keeps the
visible area inside the bounds where possible. If the view is larger than the
bounds on an axis, it is centered on that axis. Invalid values return errors.

By default, the camera renders to an offscreen texture at its virtual resolution.
The image is presented with nearest-neighbor sampling at the largest integer
scale that fits, centered with black letterbox bars. When the physical window
is smaller than the virtual resolution, it instead scales down fractionally
to fit; that case cannot be pixel-perfect. The default camera keeps its smooth
simulation position but snaps its rendered center to the virtual-pixel grid,
then respects bounds. Rotated or subpixel-positioned objects and fractional
zoom can still produce pixel-grid artifacts.

For finer geometry and smoother camera movement, opt into `CameraRenderMode::Smooth`:

```rust
use rust_game_engine::{Camera2d, CameraRenderMode};

let mut camera = Camera2d::new([320, 180])?;
camera.set_render_mode(CameraRenderMode::Smooth)?;
assert_eq!(camera.render_resolution(), [1280, 720]);
# Ok::<(), Box<dyn std::error::Error>>(())
```

Smooth mode rasterizes the entire scene at four times the virtual width and
height while keeping the same world view, zoom, HUD coordinates, viewport and
letterboxing. It does not snap the camera center. Sprites still use their
chosen texture filter, including nearest-neighbor pixel art. The presentation
pass also remains nearest-neighbor; on a smaller viewport it must downsample,
so the additional detail is most visible at 1280×720 or larger for this example.
This is not antialiasing: diagonal edges may still show some steps, and the
source sprites do not gain detail. Rendering 16 times as many pixels uses more
GPU memory and work; an unsupported texture size returns an error. Switch back
to `CameraRenderMode::PixelPerfect` to restore the previous behavior.

`camera.viewport([width, height])` describes the viewport in physical window
pixels, including its offset. `world_to_screen` and `screen_to_world` use
physical pixels with a top-left origin and downward y; `screen_to_world`
returns `None` in letterbox bars. Use `camera.mouse_world_position(&input,
[width, height])` with the current physical window size (available from
`WindowHandle::state()`) to obtain the world position under the cursor. These
conversions use the camera position actually rendered, snapped only in
pixel-perfect mode. Zero-sized
windows return no coordinate.

The optional GPU pixel test for scaling, letterboxing, and camera snapping is
`cargo test -p rust_game_engine gpu_virtual_rendering_scales_pixels_letterboxes_and_snaps_camera -- --ignored`.

## Reusable 2D rendering

`RenderScene` collects commands during `render_scene`; the renderer executes
them afterward. The original `draw_triangle` and `draw_rectangle` still draw
first, with the latter replacing the previous legacy rectangle. `draw_sprite`
queues a world sprite on layer zero. For layers and screen coordinates, submit
a `SpriteDrawCommand` with `DrawOptions`:

```rust
use rust_game_engine::{DrawOptions, Rectangle, RenderScene, RenderSpace, Sprite, SpriteDrawCommand};

fn draw(scene: &mut RenderScene, sprite: Sprite) -> Result<(), Box<dyn std::error::Error>> {
    scene.set_y_sort(2, true);
    scene.submit_sprite(SpriteDrawCommand {
        sprite,
        options: DrawOptions {
            layer: 2,
            sort_origin: Some([0.5, 0.0]), // local bottom-center, often an object's feet
            ..DrawOptions::default()
        },
    })?;
    let hud = DrawOptions { space: RenderSpace::Screen, ..DrawOptions::default() };
    let frame = Rectangle { position: [36.0, 164.0], size: [56.0, 10.0], rotation: 0.0 };
    scene.draw_filled_rectangle(frame, [0.1, 0.4, 0.2, 0.8], hud)?;
    scene.draw_rectangle_outline(frame, 1.0, [1.0; 4], hud)?;
    scene.draw_line([8.0, 151.0], [64.0, 151.0], 1.0, [1.0; 4], hud)?;
    Ok(())
}
```

Colors are linear RGBA values from 0 to 1. Lines have flat ends; outlines
are drawn inside the rectangle and become filled if their thickness reaches
half the smaller dimension. Invalid commands return errors without adding
partial geometry.

World commands draw before screen commands; within each space, lower layers
draw first. Ties preserve submission order. Y sorting is opt-in per layer:
higher world Y draws first so lower Y appears in front, with equal-Y ties
remaining stable. A sorting origin uses the sprite's normalized local
coordinates and follows its transform; by default the sprite position is used.
The screen uses virtual pixels from the bottom-left, unaffected by camera
movement or zoom, and is drawn inside the letterboxed viewport. Without a
camera, both spaces use normalized device coordinates. Screen commands always
draw after world commands, irrespective of layer.

Each draw call has CPU and driver overhead. The renderer shares one quad and
index buffer and uploads per-sprite instance data into reusable, dynamically
grown buffers. Consecutive commands with the same texture and filter share an
instanced draw call; texture/filter changes and the 4096-instance (or lower
GPU buffer) limit split batches. Commands are never regrouped across
intervening draws, which preserves transparency and layer ordering. Filled
primitives use the same batched path. The camera's rendered visibility bounds conservatively cull
offscreen world sprites, including rotated sprites; screen commands are not
camera-culled.

`Engine::window_handle()` can be saved before `run_application`. Its
`state()?.and_then(|state| state.render_stats)` reports the latest successfully
presented frame's draw calls, rendered and culled sprite counts, and CPU
rendering time. Counts exclude primitives from sprite totals but include
legacy geometry and the presentation pass in draw calls. CPU time measures
preparation and submission, not asynchronous GPU execution. Minimized windows
and skipped frames retain the last successful statistics.

Run all adapter-dependent graphics tests with
`cargo test -p rust_game_engine -- --ignored`.

## Grid mathematics

`Grid` describes a bounded rectangular grid; it does not yet store or render
tiles. Construct it with a lower-left `GridCoord`, a number of columns and
rows, and a positive, finite `Vec2` tile size in world units. Grid and world X
increase right and Y increases up. Tile `(0, 0)` starts at world `(0, 0)`;
the grid's minimum coordinate only determines which tiles are in bounds.

```rust
use rust_game_engine::{Grid, GridCoord, GridError, Vec2};

fn example() -> Result<(), GridError> {
    let grid = Grid::new(GridCoord::new(-2, -1), 4, 3, Vec2::new(16.0, 32.0))?;
    let tile = grid.world_to_grid(Vec2::new(-0.5, -0.5))?;
    assert_eq!(tile, GridCoord::new(-1, -1));
    assert_eq!(grid.index_of(tile), Some(1));
    assert_eq!(grid.coord_at(1), Some(tile));
    assert_eq!(grid.grid_to_world(tile)?, Vec2::new(-16.0, -32.0));
    assert_eq!(grid.neighbors4(tile).len(), 3);
    Ok(())
}
```

World-to-grid conversion uses floor, so negative positions map correctly.
Each tile includes its lower edges and excludes its upper edges. Coordinate
conversion works even outside the bounded grid; use `contains` or `index_of`
to check bounds. Array indices run left-to-right, then bottom-to-top.
`neighbors4` and `neighbors8` return only in-bounds neighbors; an out-of-bounds
starting tile returns none.

World positions use `f32`, so not every tile boundary is exactly representable.
`grid_to_world` rounds an inexact lower boundary into its tile so it maps back
to the same coordinate, and returns an error if no such `f32` position exists.
Invalid tile sizes, nonfinite positions, and coordinate overflow also return
explicit errors.

## Tilesets and tilemaps

A `TileId` identifies a definition within a `Tileset`. Each definition shares
a texture and atlas region, filtering mode, collision property, and optional
named TOML metadata. Duplicate IDs and invalid regions are rejected. Collision
is data for game logic (`None` or a solid full tile); the engine does not yet
perform physics or collision detection.

```rust
use rust_game_engine::{
    Atlas, Grid, GridCoord, TextureFilter, TileCollision, TileDefinition,
    TileId, TileProperties, Tilemap, Tileset, Vec2,
};

fn make_map(atlas: &Atlas) -> Result<Tilemap, Box<dyn std::error::Error>> {
    let mut properties = TileProperties {
        collision: TileCollision::Solid,
        ..TileProperties::default()
    };
    properties.metadata.insert("description".into(), "flower".into());
    let mut tileset = Tileset::default();
    tileset.register(TileId(1), TileDefinition {
        texture: atlas.texture().clone(),
        region: atlas.region("flower")?,
        filter: TextureFilter::Nearest,
        properties,
    })?;
    let grid = Grid::new(GridCoord::new(-8, -4), 16, 8, Vec2::splat(16.0))?;
    let mut map = Tilemap::new(grid, tileset);
    let ground = map.add_layer(0)?;
    map.set_tile(ground, GridCoord::new(0, 0), TileId(1))?;
    assert_eq!(map.tile(ground, GridCoord::new(0, 0))?, Some(TileId(1)));
    Ok(map)
}
```

Layers are separate row-major arrays of optional IDs. `set_tile` replaces and
returns the previous tile; `remove_tile` returns the removed ID. Invalid
layers, coordinates, and unregistered IDs return errors. Add layers with
`add_layer(render_layer)` and use `set_layer_visible` to hide or show them.
Lower render-layer values draw first, and equal values preserve submission order.
The map owns its tileset; `register_tile` adds definitions later without
replacing IDs that are already in use.

In `render_scene`, set the scene camera first, then call
`map.draw_visible(scene)?`. It searches the camera's visible grid range and
submits intersecting tiles from visible layers as batched world sprites.
Keep that camera unchanged for the rest of the callback. With no camera,
`draw_visible` submits the whole map; `draw_all` always submits the whole map,
though the renderer can still cull its sprites. Both methods return the
number of submitted tiles. Without a camera, tile world positions are treated
as normalized device coordinates by the existing renderer.

## Map files and chunked tilemaps

`LoadedMap::load_native(path)` loads the engine's version 1 JSON format, and
`LoadedMap::load_tiled(path)` imports an orthogonal Tiled JSON map. Both
return a `LoadedMap` with a sparse `tiles` map, an ordered layer hierarchy,
and custom properties. Paths to PNG images are relative to the map or the
external JSON tileset that references them. Loading returns an error for bad
dimensions, missing files, duplicate IDs, invalid regions, or unknown tiles.

The native format uses world-oriented grid coordinates: X increases right and
Y increases up. `bounds` is optional; omit it for a growable map. Cells are
sparse, and an absent cell is empty. This example refers to the bundled PNG
when saved in the assets directory:

```json
{
  "version": 1,
  "tile_size": [16, 16],
  "bounds": { "min": [-2, -2], "size": [4, 4] },
  "tiles": [
    {
      "id": 1,
      "image": "sprites.png",
      "region": { "x": 0, "y": 0, "width": 16, "height": 16 },
      "solid": true,
      "properties": { "terrain": "grass" }
    }
  ],
  "properties": { "name": "Example" },
  "layers": [
    {
      "kind": "tiles",
      "name": "ground",
      "cells": [{ "x": -1, "y": 0, "tile": 1, "flip_x": true }]
    },
    {
      "kind": "objects",
      "name": "objects",
      "objects": [{ "id": 1, "name": "spawn", "position": [0, 0], "shape": "point" }]
    }
  ]
}
```

Native cells optionally accept `flip_x`, `flip_y`, and `flip_diagonal`.
Layers and objects default to visible. Objects support `rectangle`, `ellipse`,
`point`, `polygon`, and `polyline` shapes; polygons and polylines have a
`points` array of local `[x, y]` coordinates. Position is the top-left anchor
for rectangles and ellipses; size is nonnegative and rotation is counterclockwise
in radians. Map, layer, and object properties retain JSON values and their
types. Tile properties are converted to TOML metadata and cannot contain null.

The Tiled importer supports finite maps and infinite chunks, JSON arrays or
base64 layer data (uncompressed, zlib, gzip, or zstd), the three orthogonal
flip flags, embedded or external JSON tilesets, PNG atlas and image-collection
tilesets, tile animations, nested groups, object layers, and custom properties.
A boolean tile property named `solid` sets full-tile collision; other tile
properties are metadata. Group visibility, opacity, and offsets are inherited
at load time. Objects are data for the application, not automatically drawn or
collided. A finite map's top edge is at `height * tileheight` in world Y; an
infinite map's Tiled origin is world `(0, 0)`. Tiled rotation and polygon Y
coordinates are converted to the engine's Y-up convention. Layer visibility
can be changed through `map.tiles.set_layer_visible(index, visible)`; the
imported hierarchy describes the initial state and is not synchronized with
later tilemap edits.

Only orthogonal, right-down maps are supported. XML `.tsx` tilesets, image
layers, tile/text/template objects, tile collision object groups, tint,
non-default parallax or blend modes, and transparent-color keys are rejected;
grid-sized tileset rendering and non-default fill modes are also rejected.
Export external tilesets as JSON and use PNG transparency instead. Tiled
editor-only data and features not represented by these APIs are not simulated.

`ChunkedTilemap` uses sparse 16-by-16 chunks, including at negative coordinates.
Pass `None` for bounds to allow tiles to be added anywhere. `set_tile` edits or
removes a cell and `take_modified_chunks` drains the changed chunk coordinates.
Edits invalidate cached sprite transforms, including adjacent chunks affected
by autotiling; unchanged static transforms are reused on subsequent frames.
Textures and GPU instance buffers are reused, but visible instance data is
still submitted each frame. Animations use the supplied simulation time:

```rust
# use rust_game_engine::{LoadedMap, RenderScene, Time};
fn draw_map(map: &mut LoadedMap, scene: &mut RenderScene, time: &Time)
    -> Result<(), Box<dyn std::error::Error>>
{
    map.tiles.draw_visible(scene, time.elapsed())?;
    Ok(())
}
```

Define animation frames with `set_animation`, using positive durations and
registered tile IDs. `time.elapsed()` respects pause and time scaling; use
`fixed_elapsed()` instead when animation should follow completed fixed steps.
For autotiling, `set_autotile_rule` takes 256 registered tile IDs, indexed by
an eight-neighbor bit mask: east, northeast, north, northwest, west, southwest,
south, southeast, from bit 0 to bit 7. Paint connected cells with
`paint_autotile`; only cells in the same group connect. Animation and autotile
rules are runtime APIs; the native JSON format does not define them.

## Entity component system

Game state lives in a `World`: **entities** are bare identities, **components**
are plain data attached to them (any type with `impl Component for T {}`), and
**systems** are functions that query the world.

- **Entities.** `world.spawn()` allocates an `Entity { index, generation }`.
  Despawning frees the index for reuse and bumps its generation, so an old
  handle to a recycled slot is detected as stale (`is_alive` is false and
  operations return `EcsError::InvalidEntity`) instead of touching the new
  entity.
- **Storage.** Each component type has its own `SparseSet<T>`: a sparse index
  from entity to a position in a dense array. Insert, remove, and lookup are
  O(1), iteration is over a packed array, and adding or removing components
  at runtime is cheap, which suits a game where components change often. A
  `ComponentRegistry` keeps one set per type behind the type-erased
  `ErasedStorage` trait (found by `TypeId`), which is how `despawn` removes an
  entity's components without knowing their types.
- **Components.** `insert`, `remove`, `has`, `get`, `get_mut`, and `count`.
- **Queries.** `world.query::<(&A, &B)>()` yields entities that have all the
  listed components; `query_mut::<(&mut A, &B)>()` allows mutation. `Option<&T>`
  is an optional component, and `With<T>` / `Without<T>` filter without
  borrowing. `query_one` and `query_one_mut` target a single entity. Asking
  for the same component twice with any mutable use returns
  `EcsError::QueryConflict`, so aliasing is rejected without `unsafe` code.

The old `GameObject`/`ObjectWorld` types are gone: transforms, sprites,
characters, colliders, and animators are all components, and movement,
collision, and animation are systems over a `World`.

## Systems, resources, and events

Chapter 16 adds the machinery that runs the world: systems, shared resources,
events, and deferred commands.

- **Systems.** A `System` is anything with `fn run(&mut self, &mut World) ->
  SystemResult`; plain functions and closures qualify automatically, and a
  `move` closure can keep its own state. Errors are boxed (`SystemError`) so
  each system can use its own error type.
- **Schedules.** `Schedule::add_system(SystemConfig::new(name, system))`
  registers a system, with `.stage(Stage::..)` (`First`, `PreUpdate`,
  `Update`, `PostUpdate`, `Last`), `.before(name)` / `.after(name)`
  constraints, and `.run_if(|world| ..)` conditions (`resource_exists::<T>()`
  is one). Stages run in order; inside a stage systems run in registration
  order adjusted by a stable topological sort. Unknown names, cycles,
  duplicates, and constraints that contradict the stage order are reported
  as `ScheduleError` before any system runs. `execution_order()` shows the
  resolved order.
- **Resources.** `world.insert_resource(value)` stores one value per type.
  `resource::<T>()` and `resource_mut::<T>()` take `&World` and return
  guards backed by a `RefCell`, so different resources can be borrowed
  together and a conflicting borrow returns `ResourceError::Borrowed`
  instead of panicking. `resource_scope` takes a resource out while a
  closure also gets `&mut World`. Because the engine owns `Time` and `Input`
  and only lends them to the application, `lend_resource(&mut value, ..)`
  exposes a borrowed value as a resource for the duration of a call (both
  types are `Clone` for this reason).
- **Assets.** `AssetManager::new(root)` loads textures, atlases, and animation
  sets relative to a root, caches them, and rejects absolute or `..` paths.
  It is meant to live in the world as a resource.
- **Events.** `world.register_event::<E>()` creates a double-buffered queue.
  `send_event` pushes; consumers keep an `EventCursor<E>` and call
  `events::<E>()?.read(&mut cursor)`, so every consumer sees each event once.
  An event lives for two `update_events` calls, so a reader that runs once
  per frame never misses one; build exactly one schedule per world with
  `.updates_events(true)` to advance the queues. Built-in systems send
  `CollisionEvent` (`collision_system`) and `EntityAnimationEvent`
  (`animation_system`); games define their own event types freely.
- **Deferred commands.** `world.commands()?` returns a `CommandBuffer` that
  can be filled while queries are running: `spawn()`, `entity(e).insert(..)`,
  `.remove::<T>()`, `.despawn()`, and `push(closure)`. A schedule applies the
  buffer after every stage (a synchronization point); `apply_commands()` does
  it by hand. All commands are attempted and failures are collected in one
  `CommandError`.

The sandbox runs this way: a fixed schedule updates collisions and a
per-frame schedule (which owns event lifetimes) handles a custom
`WaveRequested` event, movement-based animation selection, animation
playback, and logging of collision and animation events. Its animation files
come from an `AssetManager` resource.

## Asset management

`AssetManager` (usually a world resource) loads files below an asset root and
shares them.

- **Ids and handles.** `AssetId` is a normalized relative path (`./a.png` and
  `a.png` are one id; absolute paths and `..` are rejected). `load::<A>(path)`
  returns a typed `Handle<A>`; loading the same path again returns an equal
  handle and never reads the file twice (also for an async load in flight).
- **Fallbacks.** `get(&handle)` returns the asset, or the registered fallback
  while it is loading, failed, or unloaded. Textures fall back to a magenta
  checkerboard; use `set_fallback` for other types.
- **Loaders.** `AssetLoader` has `load` (may run on a worker thread) and
  `finalize` (always runs on the thread that polls the manager). Built in:
  `TextureLoader`, `AtlasLoader`, `AnimationLoader`, `MapLoader` (Tiled JSON,
  or `*.native.json`) and `DataLoader<T>` (any serde type from `.toml` or
  `.json`, giving `DataFile<T>`). Register more with `register_loader`.
- **Dependencies and sharing.** Everything a loader reads through its
  `LoadContext` is tracked: `dependencies(&handle)` lists an atlas's image,
  a map's tilesets, and so on. Textures are shared by path, so an atlas and a
  texture asset use one decoded image and one GPU upload.
- **Usage and unloading.** Each live handle counts as a use (`usage`).
  `unload_unused()` removes assets nobody holds; `unload(&handle)` removes one
  explicitly.
- **Background loading.** `load_async` and `preload` start loads on a small
  worker pool; `poll()` / `update()` install results, `wait_idle()` blocks,
  and a panicking loader becomes a `Failed` status. Workers only decode CPU
  data: GPU upload happens lazily on the render thread, and `finalize` runs on
  the polling thread.
- **Hot reload.** `set_hot_reload(Some(interval))` makes `update()` compare
  file modification times (polling, so no extra dependency). Changed assets,
  including ones whose dependencies changed, reload in the background; the old
  asset stays usable and a failed reload keeps it.
- **Events.** `take_events()` yields `AssetEvent`s (`Loaded`, `Reloaded`,
  `Failed`, `Unloaded`); `asset_system` forwards them as ECS events.

The sandbox runs `asset_system` first every frame with hot reload on, so
editing `assets\player.toml` or a PNG while it runs makes the manager reload
the asset and log the event (the sandbox's animator keeps the set it already
holds; use `get` on a handle to see updates).

## Scenes, worlds, and prefabs

- **Worlds.** `Worlds` owns named `World`s (a default `main` world plus any
  created with `create`); `WorldId`s are never reused and the default world
  cannot be destroyed. `WorldEntity` pairs a world with an entity.
- **Persistent vs temporary.** Entities are temporary unless marked
  `Persistent` (`world.mark_persistent(entity)`). `despawn_temporary` removes
  everything else; persistent children of a temporary parent are detached
  first so they survive.
- **Prefabs.** A prefab is a TOML file: `[components.<name>]` tables, an
  optional `prefab = "base.toml"` to inherit from, and `[[children]]` nested
  prefabs. Overrides merge table by table (children are appended, base cycles
  are errors). Built-in component names are `transform`, `visible`, `layer`,
  `collider`, `character` and `sprite`; register more with
  `PrefabRegistry::register::<T>(name)` (serde). `validate` dry-runs a prefab
  and `capture` turns an entity back into one.
- **Scenes.** A scene file is a list of `[[entities]]` prefab nodes. A
  `SceneManager` registers scenes by `SceneId` (from a file and/or a `Scene`
  hook with `enter`/`exit`) and switches with `Transition::Instant` or
  `Transition::Fade`. A switch loads and validates the new file first, so a
  broken scene leaves the current one intact; then it runs `exit`, removes
  temporary entities and scoped resources (except `preserve_resource`
  ones), instantiates the new entities, runs `enter`, and sends
  `SceneChanged`.
- **Plugins and builder.** `EngineBuilder` collects `Plugin`s, which register
  systems (`Phase::Startup/Fixed/Frame`), resources, events, asset loaders and
  render hooks, then `build()` makes a `Game`. `DefaultPlugins` bundles the
  asset, scene, collision and animation plugins. The crate root exports the
  public API (and a `prelude`); `unreachable_pub` is denied so internals stay
  `pub(crate)`.

The sandbox's own wiring now lives in a `SandboxPlugin` inside the sandbox
crate. Press `C`, then `B`, then `N` to fade between the `meadow` and `cave`
scenes (`assets\scenes`); the player, hat layer and trigger zone persist.

## Text rendering

`Fonts` (a world resource added by `TextPlugin`, part of `DefaultPlugins`) loads
fonts, lays text out, and draws it as textured sprites from a shared glyph atlas.

- **Fonts**: `Fonts::load(path)` reads TTF/OTF files (via `fontdue`) or a
  bitmap-font `.toml` (`image`, `cell_width`, `cell_height`, `characters`,
  `baseline`, `spacing`, `[kerning]`). Bitmap fonts scale by whole multiples of
  their cell height so pixel art stays sharp. `assets\fonts` bundles Press
  Start 2P (SIL OFL, license included).
- **Atlas**: glyphs are rasterized once per (font, glyph id, size), packed
  into a shelf-packed atlas texture that starts at 256x256 and doubles up to
  4096. The renderer uploads it lazily like any other texture.
- **Shaping and bidi**: vector fonts are shaped with `rustybuzz` (HarfBuzz), so
  ligatures, contextual forms (joined Arabic) and mark positioning work. The
  Unicode bidirectional algorithm (`unicode-bidi`) reorders mixed
  left-to-right/right-to-left lines. Runs are split by font, size, color,
  direction and script. `assets\fonts` also bundles Noto Sans Arabic (OFL) for
  tests and the demo; add it to `TextStyle::fonts` as a fallback.
- **Asset manager**: `Fonts::load_asset(&mut assets, "fonts/x.ttf")` loads
  through `AssetManager` (`FontLoader`), so fonts are shared, bitmap-font
  images are tracked as dependencies, and `font_system` applies hot reloads
  (swapping the font and clearing the atlas).
- **ECS**: the `Text` component (`content`, `style`, `layout`, `offset`,
  `space`, optional `rich`) draws at its entity's position, honoring
  `Visibility`, `RenderLayer` and parents; `Game` calls `World::draw_text`
  every frame.
- **Layout**: `TextLayoutOptions { max_width, align }` gives word wrapping and
  left/center/right alignment; `\n` breaks lines; kerning and letter spacing
  are applied; `Fonts::measure` returns the size without drawing.
- **Styling**: `TextStyle` sets size, color, shadow, outline, letter/line
  spacing, `crisp()` (hard-edged pixel glyphs) and fallback fonts.
- **Rich text**: `draw_rich_text` understands `[color=#rrggbb|name]`,
  `[size=N]`, their closing tags, and `[[` for a literal bracket.
- **Limits**: alignment is physical (left/center/right), not start/end;
  letter spacing can disturb joined scripts; a size or color change splits a
  shaping run, so joining does not continue across it; very long words wrapped
  mid-word can split a ligature; layout is not cached between frames.

In the sandbox press `C`, then `Y` to show the text demo.

## UI framework

The `ui` module is a retained tree of nodes, held by the `Ui` resource
(added by `UiPlugin`, part of `DefaultPlugins`). `Ui::add(parent, node)`
returns a generational `UiId`; removing a node removes its subtree.

- **Coordinates**: UI space is virtual screen pixels, origin top-left, y down,
  matching the scene camera's resolution. `UiScaling::Fixed(n)` or
  `UiScaling::Reference { size }` (fit scaling) scales it for different
  resolutions. Drawing needs a scene camera. Text is rasterized at its scaled
  size, and its final origin is snapped to whole virtual pixels after scaling
  and alignment to avoid extra filtering blur. Logical layout and hitboxes
  are unchanged.
- **Nodes** (`UiNode`, built with `with_*` methods): placement, width/height
  (`Fixed`, `Percent`, `Auto`, `Fill(weight)`), min/max size, margin, padding,
  layout, background, border, text or image content, `visible`, `z`
  (paint order among siblings) and `clip_children`.
- **Layout**: `Free` (absolute positions and anchors; stretching anchors fill
  the parent between two anchor lines), `Horizontal`/`Vertical` stacks
  (spacing, cross-axis alignment, `Fill` shares leftover space by weight)
  and `Grid` (a column count; columns fit their widest cell). `Auto` sizes
  fit the children or content.
- **Events**: `ui_system` turns the mouse and keyboard into `UiEvent`s
  (enter/leave, down/up, click, double-click, right-click, focus, key, and
  pointer-move for a capturing node), sent through the world's event queue.
  Each event goes to the target and then up its ancestors; a node's
  `UiInputMode` is `Ignore` (never hit), `Block` (receives, stops
  propagation) or `Bubble` (receives, passes on). `capture_on_press` or
  `Ui::capture_pointer` routes the pointer to one node while dragging.
  Tab / Shift+Tab move focus between `focusable` nodes; Enter and Space
  click the focused one.
- **Consumed input**: when the pointer is over a hittable node, or the
  keyboard is focused on a node, `Input` hides mouse/keyboard buttons, actions
  and axes from game code for that frame (`Input::pointer_blocked`). The
  low-level `mouse_*`/`key_*` calls are not filtered.
- **Limits**: clipping is done on the CPU and snaps to whole texels; there are
  no text-entry/character events; a focused node blocks all game keyboard
  input until Escape or a click elsewhere; grids have no spans; the layout
  re-measures subtrees, which is fine for small UIs.

In the sandbox press `C`, then `U` to show a widget gallery.

## UI widgets

Widgets live in `ui/` next to the framework and are built with `Ui::add_*`
methods. They need a [`Theme`] (`ui.set_theme(Theme::new(font))`); builders
return `UiError::MissingTheme` otherwise. Widgets report through the
`WidgetEvent` event (`Pressed`, `Toggled`, `ValueChanged`, `TextChanged`,
`TextSubmitted`, `TabSelected`, `OptionSelected`, `DialogClosed`,
`DragStarted`, `DragCancelled`, `Dropped`, `DropRejected`).

- **Basic**: `add_label`, `add_image`, `add_panel`, `add_button`,
  `add_checkbox`, `add_slider`, `add_progress_bar`, `add_text_input`
  (typed text comes from `Input::typed_text`; caret, Backspace/Delete,
  Home/End, Enter submits, optional length limit).
- **Containers**: `add_scroll_view` (wheel, draggable scrollbar, keyboard
  focus scrolls into view), `add_tabs`, `add_dialog` (modal: confines focus,
  swallows clicks, Escape closes), `add_dropdown`, and `set_tooltip`
  (appears after 500 ms hover).
- **Styling**: each widget role has a style per state (normal, hover,
  pressed, focused, disabled) with a background, border, text color and an
  optional `NineSlice` skin whose corners keep their size. Disable with
  `set_enabled`. Themes load from TOML with `Theme::from_toml`/`Theme::load`;
  unknown keys are errors, and a widget table with `normal` derives missing
  states (disabled is dimmed). Widget text is antialiased by default; set
  `theme.crisp_text = true` (or `crisp_text = true` in TOML) for pixel-art
  fonts to use binary glyph coverage and nearest-neighbor filtering:

  ```toml
  font_size = 8.0
  [button.normal]
  background = [0.2, 0.3, 0.6, 1.0]
  [button.hover]
  background = [0.3, 0.4, 0.8, 1.0]
  [button.pressed.skin]
  texture = "button.png"      # loaded once, however often it is named
  insets = [2.0, 2.0, 2.0, 2.0]
  ```
- **Drag and drop**: `make_draggable(node, kind, data)` and
  `make_drop_target(node, &[kinds])`. A drag starts after 4 px of movement,
  shows a preview that follows the pointer, and ends in `Dropped` or
  `DropRejected`; Escape cancels. A short press is still a click.
- **Navigation**: Tab cycles focus; arrow keys and the gamepad D-pad move
  focus spatially (arrows reach the game until something is focused);
  Enter/Space/gamepad South activate, Escape/East cancel. Sliders and tabs
  keep left/right for themselves.
- **Limits**: scroll views are vertical only; text input has no selection,
  clipboard or IME; a focused UI node blocks game keyboard/gamepad input, and
  the D-pad press that first focuses the UI still reaches the game; dropdown
  lists are root popups so a dropdown inside a dialog is unsupported; drop
  validation is by numeric kind; setters such as `set_checked` do not emit
  events; `restyle` overwrites manual background/border/text color on widget
  nodes.

## Game menus and UI state

`MenuPlugin` (part of `DefaultPlugins`) adds a screen stack, standard game
screens, and bindings between game state and widgets.

- **Screens**: `Screens` is a resource. Register a screen with
  `register(id, ScreenOptions, builder)`, then `push`, `replace`, `pop`,
  `close`, `toggle` or `clear`. Requests are applied by the `screens` system.
  Each open screen is a full-size UI root (z = 100 + 10 per level). Modal
  screens block the pointer and keep keyboard focus inside; Escape closes a
  closable screen. `ScreenEvent` reports `Opened` and `Closed`.
- **Pausing and transitions**: `PausePolicy::Pause` pauses `Time` while the
  screen is open, but never clears a pause the game set itself.
  `ScreenTransition::Fade` fades with real time, so it works while paused.
- **Standard screens**: `MAIN_MENU_SCREEN`, `PAUSE_MENU_SCREEN`,
  `SETTINGS_SCREEN`, `CONTROLS_SCREEN`, `LOADING_SCREEN` (progress from
  `AssetManager::pending`) and `HUD_SCREEN` (bound to `HudState`).
  Quit and Main Menu ask for confirmation. The controls screen rebinds keys
  (Escape cancels; a key taken from another action leaves it unbound).
  `MenuConfig` sets the title and which input contexts are listed.
- **Actions**: widgets send `UiAction { source, action, value }` events.
  The menus handle `menu.*` and `settings.*` themselves and leave
  `game.new`, `game.resume`, `game.quit`, `game.main_menu` and `game.loaded`
  for the game. `Settings` is a resource and changes send `SettingsChanged`.
- **Bindings**: `Bindings::bind(widget, BindTarget, reader)` calls
  `reader(&World)` every frame and writes to the widget only when the value
  differs, so idle UI costs no updates (`updates_applied` counts writes).
  Bindings for removed widgets are dropped automatically.
- **Templates**: `Templates` holds named builders (`menu_panel`,
  `labeled_row`, or your own) instantiated with `TemplateArgs`.
- **Sandbox**: with camera mode on, `J` toggles the menu demo (HUD plus main
  menu) and `I` toggles the pause menu.
- **Limits**: controls are keyboard-only (no gamepad or axis rebinding) and
  nothing is saved to disk; fade is the only transition; screens beneath a
  modal one stay visible; change detection compares values, not dirty flags;
  standard screens are built in code, not loaded from files.

## Items and item definitions

Gameplay systems live in `crates/engine_gameplay`; the `gameplay` package
re-exports them for compatibility. Games that don't need items can skip them.

- **Definitions**: `ItemDefinition` has a stable `ItemId` (lowercase, digits,
  `_`, `.`), name, description, sprite region, `ItemCategory`, tags, max stack,
  `unique` flag, custom `Properties`, and an optional `ItemAction`.
  `ItemRegistry::load_file` reads `[[items]]` tables (see `assets/items.toml`);
  loading is all-or-nothing and rejects unknown keys and invalid values.
  `validate_sprites` / `validate_prefabs` check references via your closures.
- **Instances**: `ItemStack` references a definition by id and carries a
  quantity and per-instance metadata. `merge` respects max stack and requires
  the same item and equal metadata; `split` divides a stack. Unique items get
  a `UniqueId` and never stack. Stacks are serde-serializable.
- **Behavior**: actions are data (`consume`, `place`, `equip`, `custom`) run by
  `ItemHandler`s in `ItemBehaviors`; register your own for custom names.
  `can_use_item` validates; `use_item` validates, applies, decrements, and
  sends `ItemUsed`, `ItemEffectApplied`, `ItemPlaced` or `ItemEquipped`.
  Placing instantiates a prefab at the target (subject to `PlacementRules`);
  equipping fills a slot in the `Equipment` component and returns the swapped
  item.
- **Setup**: `ItemsPlugin::new(registry)` installs everything.
- **Sandbox**: with camera mode on, `V` eats a healing flower and logs the
  effects.
- **Limits**: effects are reported as events only (no built-in stats); item
  files load from a path, not through `AssetManager` or hot reload; equip slots
  are just names; the sandbox window was not run
  for this chapter.

## Inventory system

Also in `crates/engine_gameplay` (`InventoryPlugin`, which requires `ItemsPlugin`).

- **Data**: `Inventory` is a fixed list of `Slot`s (empty or holding an
  `ItemStack`) with lookup, counting (`count`, `contains`), `available_capacity`
  and `can_fit`. It is an ECS component. `Slot`s can carry a `SlotRestriction`
  (any, category, tag, equip slot).
- **Operations**: `add` (fills stacks, then empty slots, returns leftovers),
  `try_add` (all or nothing), `take`, `remove_item`, `swap`, `move_to`,
  `merge_slots`, `split`, `sort`, `expand`, and `transaction`, which rolls back
  every change if the closure fails.
- **Many inventories**: `Container` entities (`spawn_container`),
  `EquipmentInventory` (named restricted slots, used by the equip handler),
  `transfer` / `move_between` across entities, and `InventoryChanged` events.
- **Interface**: `InventoryUi` (a resource) builds `PanelSpec` panels of slot
  widgets with icons (`ItemSprites`), quantities and tooltips. Click selects,
  Shift+click quick-transfers to the next visible panel, right-click splits a
  stack, and dragging moves, merges or swaps. Only changed slots are redrawn.
- **Hotbar**: `Hotbar` references backpack slots; keys 1-0 and the scroll wheel
  pick the active slot, and `use_active_item` uses it. `ItemVisuals` shows the
  held and worn items as child sprites.
- **Sandbox**: with camera mode on, `E` toggles the hotbar, backpack, worn
  and chest panels; `V` uses the active hotbar item.
- **Limits**: no keyboard or controller navigation of the inventory UI;
  right-click splits into an empty slot of the same inventory rather than onto
  the cursor; the quick-transfer target is simply the next visible panel;
  `Equipment` and `EquipmentInventory` are separate mechanisms; held and worn
  visuals are plain child sprites; the UI refreshes one frame late; the
  sandbox window was not run.

## World interaction

Also in `crates/engine_gameplay` (`InteractionPlugin`; the hotbar requirements need
`ItemsPlugin` and `InventoryPlugin`).

- **Targeting**: an `Interactable` component has a box, a range, a priority and
  one or more `InteractionOption`s. An `Interactor` (the actor) targets either
  the tile it faces (`TargetMode::Facing`, via `facing_tile`) or the object
  under the cursor (`TargetMode::Cursor`, from the `InteractionCursor`
  resource). Highest priority wins, then the nearest. The result is stored in
  the actor's `InteractionTarget` as `Ready` or `Denied(reason)`.
- **Range and sight**: `range` is measured to the nearest point of the box.
  Line of sight uses `SightBlockers` (closures, e.g. for a tilemap) and a
  collision raycast against `InteractionConfig::blocking_layers`.
- **Execution**: the interact key (`R` by default) or, in cursor mode, a left
  click sends an `InteractionRequest`. Requests are validated by
  `check_interaction` (range, sight, cooldown, busy, held-item requirement).
  The first option whose `Requirement` is met is used, which gives
  context-sensitive actions. Results arrive as `InteractionEvent`s (`Started`,
  `Performed`, `Interrupted`, `Denied`); game code reacts to `Performed` by
  action name. Options can be `timed` (with `interaction_progress`),
  interruptible by moving or an `InteractionCancel`, and an `Interactable` can
  have a cooldown.
- **Feedback**: `InteractionFeedback` tints the target's sprite (yellow if
  ready, red if not) and shows a prompt label such as `[R] Pick flower`, the
  denial reason, or progress for timed actions. An option can name an
  animation (sent as `InteractionAnimation` and played on the actor's
  `CompositeAnimator` if it has that state) and a sound (`InteractionSound`).
- **Sandbox**: in camera mode with the player enabled, `R` interacts and `Q`
  switches facing/cursor targeting. A flower below the player gives a flower
  (3 s cooldown), the gem on the right is a timed "chest" that opens the
  inventory, and the gem on the left needs the hoe held.
- **Limits**: interaction sounds need `AudioPlugin`, `GameplayAudioPlugin`
  and matching cues; the prompt and highlight follow the first `Interactor`
  only; cooldown is per
  interactable; line of sight does not know about tilemaps unless you add a
  `SightBlockers` closure, and the actor and target should not sit on blocking
  layers; the collision world updates on the fixed step; the sandbox window
  was not run.

## World objects and placement

Lives in `crates/engine_gameplay` (`world_objects` module, `WorldObjectsPlugin`,
added after the items, inventory and interaction plugins).

- **Definitions**: an `ObjectDefinition` (built in code) has an id, a prefab
  or sprite, an optional item that places it, a footprint, collision,
  interactions, states and transitions, health, a drop table, allowed terrain
  and whether it is rotatable or persistent. They go in an `ObjectRegistry`,
  which validates them.
- **Placing**: `check_placement` tests bounds, occupancy and terrain using the
  `ObjectGrid` resource; `place_object` spawns the entity (collider,
  `Interactable`, health). The origin is the bottom-left tile; rotation swaps
  width and height. `place_from_hotbar` places the selected item's object and
  takes one item, undoing the placement if that fails.
- **Modifying**: `remove_object` (returns the item as a pickup),
  `relocate_object`, `damage_object` (rolls the drop table with `ObjectRng`),
  and `trigger_object` for state transitions. Events: `ObjectPlaced`,
  `ObjectRemoved`, `ObjectMoved`, `ObjectDamaged`, `ObjectDestroyed`,
  `ObjectStateChanged`. `save_objects` / `restore_objects` snapshot them.
- **Interactions**: a performed interaction on an object with the action
  `hit` deals 1 damage, `remove` removes it, and any other name fires the
  transition with that trigger.
- **Pickups**: `spawn_pickup` drops an item on the ground; a `Collector`
  within its radius collects it into the backpack. A full inventory leaves
  the rest and sends `PickupBlocked` once.
- **Sandbox**: left click places the selected flower pot (`Tab` rotates,
  `Delete` removes the object under the cursor, returning the item), with a
  green/red ghost preview. A rock above the player breaks after three `hit`
  interactions and drops gems.
- **Limits**: objects are defined in code, not TOML; rotation changes only the
  footprint, not the sprite; pickups use distance rather than collision
  events; the only pickup notification is the event; the sandbox window was
  not run.

## Crafting, processing, and commerce

Lives in `crates/engine_gameplay` (`EconomyPlugin`, after `ItemsPlugin` and
`InventoryPlugin`). The sandbox loads examples from `assets/recipes.toml` and
`assets/processing.toml`, and has a wallet, merchant stock and a processor.

- **Recipes**: `RecipeDefinition` has an id, ingredient and output quantities,
  plus optional game-defined unlock flags. `RecipeRegistry` loads TOML
  atomically and can validate its item references. `RecipeUnlocks` can be a
  world resource or attached to the crafting entity. `recipe_availability`
  checks unlocks, ingredients and output capacity; `craft_quantity` commits
  repeated crafts to the backpack atomically and emits `RecipeCrafted`.
- **Processing**: `ProcessingStation` owns input/output `Inventory` slots, a
  bounded queue and an active job's progress. `ProcessingRegistry` loads
  processing definitions from TOML. `queue_processing` adds a job, and the
  plugin advances it using simulation time. Completed jobs emit
  `ProcessingCompleted`; full outputs keep the completed job in place until
  space is freed and emit `ProcessingBlocked` once while blocked.
- **Commerce**: `Wallet` stores integer currency. A `Merchant` owns stock,
  offers, restock limits and a balance. `purchase` and `sell` are atomic across
  inventories and currency; `restock_merchant` adds the configured quantity
  up to each offer's stock cap. `PricingRules` adjusts prices in basis points.
- **Menus**: `build_crafting_menu`, `build_processing_menu` and
  `build_shop_menu` create widgets using the existing themed UI. They show
  requirements, progress, prices and unavailable states; crafting/shop menus
  include quantity dropdowns (up to 10). `GameplayMenu::handle_events` returns
  the activated `MenuAction`; the host game dispatches it to `craft_quantity`,
  `queue_processing`, `purchase` or `sell`.
- **Limits**: the menu helpers are not tied to a specific screen stack and the
  sandbox does not open them automatically; applications choose when to
  display menus and handle their returned actions. Restocking cadence and
  recipe unlock flags are game-defined; the sandbox window was not run.

## Game time and world simulation

Lives in `crates/engine_gameplay` (`WorldSimulationPlugin`). It keeps game-world time
separate from engine time, which remains available for rendering and
real-time UI. The sandbox installs the plugin and includes a small growing
crystal example.

- **Clock and calendar**: `GameClockConfig` sets the real duration of one
  in-game minute, starting time and a configurable calendar. A calendar has
  named periods of configurable lengths (the default is four 28-day seasons).
  `GameClock` tracks minutes, hours, days and dates; advancing or skipping
  time emits minute, hour, day, daily-reset and period events. `skip_game_time`
  advances exact game minutes and the corresponding world simulation delta.
- **Scheduled simulation**: `schedule_event` supports one-time and repeating
  events. `schedule_object_transition` delays an object's registered
  interaction transition. `DailyReset` restores selected world-object state
  at day boundaries. `PeriodicResourceGenerator` adds items to an inventory
  at game-time intervals, retaining production that does not fit. Systems can
  calculate elapsed time for unloaded areas with `unloaded_area_elapsed`.
- **Environment**: `WorldConditions` stores global weather, temperature,
  growth multiplier and flags; `MapConditions` supports area overrides and
  local flags. `WeatherTable` configures weighted weather by calendar period.
  `WorldRng` is a deterministic seeded generator; `has_condition`,
  `weather_for` and `growth_multiplier` expose conditions to game rules.
- **Lifecycles**: `LifecycleRegistry` defines named stages, time required to
  advance, optional condition gates and sprites. Add a `Lifecycle` component
  to any entity; time and environmental growth multipliers advance its stage.
  Renewable definitions cycle back to their first stage. Stage changes emit
  `LifecycleStageChanged`.
- **Limits**: calendar, weather, lifecycle and scheduled-event definitions
  are currently configured in code; unloaded areas use an elapsed-time helper
  rather than automatic persistence or catch-up; daily resets and resource
  generators are opt-in components; the sandbox window was not run.

## Pathfinding and navigation

The `gameplay` crate provides an opt-in navigation grid. Build a `NavGrid`
from a `Tilemap`, set positive per-tile costs, and call `refresh_tiles` or
`refresh_objects` after the corresponding world data changes. Object refresh
uses the solid footprints of all live `WorldObject` entities in that world;
the application must keep its grid and object data scoped to the same map.

`find_path` supports breadth-first search (fewest steps), Dijkstra, and A*.
Diagonal movement is optional and cannot cut blocked corners. Paths include
both endpoints; unreachable destinations return `None`. Diagonal steps cost
the same as cardinal steps entering the same tile.

Attach a `PathFollower` to an entity with a `Character` and call `follow_path`
each fixed update. Supply nearby occupied cells to replan around moving
obstacles. Set an arrival radius below half the smallest tile dimension and
choose it for the character's speed, acceleration, and fixed timestep. This
is grid-based avoidance, not a replacement for dynamic collision physics.

`MapGraph` stores directed exits and entrances and finds routes by number of
map transitions. `MapTravel` tracks timed transit even when maps are unloaded.
The host must walk entities to each exit, start and advance transitions,
load or persist maps as needed, and place the entity at the destination;
map routes do not check local reachability between entrances and exits. These
APIs are not yet wired into an automatic NPC or scene-loading system.

## NPCs and AI

The `gameplay` crate provides opt-in NPC definitions and runtime components.
Register each unique character in `NpcRegistry` with its name, animation set,
sprite size, movement settings, optional collider, schedule and AI parameters.
`spawn_npc` creates its character, sprite, animator, interactor and brain;
`save_npc` and `restore_npc` serialize identity, map, position and custom
string data. A character id can be spawned only once per world.

`NpcSchedule` selects daily activities by time, condition and priority;
entries repeat across midnight. Conditions can use weather and event tags.
`AiContext::from_world` reads the game clock and global/map conditions.
`NpcBrain` supports prioritized state transitions and temporary interruptions;
ending an interruption reselects the current schedule. Its optional immediate
behavior tree overrides the normal state, but not an explicit interruption.
Use `perceive` to select the closest candidate within the configured range.

Call `update_npc` on each fixed step with the current map's navigation grid,
context, nearby obstacles, seeded RNG and optional tilemap. Idle, wandering,
same-map destinations and interaction requests are supported. Near and distant
decision intervals throttle AI decisions without skipping movement updates.
Tile-aware movement requires a collider, and interaction behaviors require
the interaction event queues (normally installed by `InteractionPlugin`).
The configured arrival radius must be less than half the smallest tile size.

NPC updates, persistence and cross-map travel remain host-driven: the caller
supplies candidate targets and context, handles activities and interaction
results, moves NPCs between maps when `required_map` is returned, and saves
and restores entities for unloaded maps. Saves do not include active paths,
state-machine transitions or in-progress interactions. NPCs are not yet
automatically spawned or controlled in the sandbox.

## Dialogue and scripted sequences

The `gameplay` crate can load validated TOML dialogue graphs through
`DialogueRegistry`; see `assets/dialogue.toml`. Nodes contain speaker and
portrait identifiers, text, conditional choices and transitions, and actions.
`GameState` stores serializable boolean flags and integer variables. Conditions
can also query an inventory, game time, weather, world tags and NPC data.

`DialogueSession` applies entry and choice actions, reveals Unicode characters
over time, and reports game-defined actions to the caller. Use
`register_dialogue_screen` and pass its id to the session for modal input
capture; screen operations are applied by the engine's next screen update.
`DialogueView` builds a basic panel, updates text and choice buttons, and
maps widget presses to session inputs. The host resolves portrait identifiers,
forwards button actions, and closes or cancels the session when appropriate.

`Cutscene` runs sequences, waits and parallel branches. Movement, animation,
camera, dialogue and object-creation commands are delegated to a
game-specific `CutsceneHost`; no engine-backed host is included yet. The host
must lock and restore input and clean up its active commands. Skipping cancels
started commands and does **not** execute later actions. On an update error,
call `skip` to perform cleanup. Neither dialogue nor cutscenes are wired into
the sandbox automatically.

## Progression and gameplay rules

The `gameplay` crate provides an optional `GameplayProgress` component.
Statistics have a base, an unmodified current resource value and a clamped
effective value: additions apply before multipliers. Costs use the current
value. Modifier expiry and action cooldowns advance only when the host calls
`advance` with its chosen time source. Statistics and skills expose drainable
change and level-up events. Skill thresholds are cumulative experience values.

Actions check prerequisites, pay costs and apply effects to the actor or a
separate target atomically. Unlocks and interaction checks share progression
requirements, including relationship thresholds. Relationships are held per
character and can be adjusted within configurable bounds.

Register quests and start them after checking prerequisites. Feed interaction,
location and custom events to the journal and call `sync_inventory` after
inventory changes. Collection objectives describe items currently held, not
items consumed; completing a quest checks the actual inventory again.
Collections track named discoveries and grant their rewards once. Quest and
collection rewards can grant items, experience, flags and unlocks; inventory,
flags and progression changes are committed together only on success.

The quest journal and collection view builders create UI snapshots. The host
must display, refresh and remove them, forward gameplay events, execute
actions, and claim rewards. These systems are not connected to the sandbox,
dialogue conditions, or a save format automatically; progression definitions
and runtime state currently live in memory.

## Audio

Audio is opt-in. Add `AssetPlugin`, then `AudioPlugin`, and optionally
`GameplayAudioPlugin` to an `EngineBuilder`. Opening the default output device
can fail; the error is returned during plugin setup. The asset manager loads
WAV, Ogg Vorbis, MP3, and FLAC as typed `Handle<Sound>` assets. No sample audio
is bundled, and the sandbox does not enable this plugin automatically.

```rust
use gameplay::GameplayAudioPlugin;
use rust_game_engine::{
    AssetManager, AssetPlugin, AudioChannel, AudioPlugin, EngineBuilder,
    EngineConfig, Sound, SoundCue, SoundCues,
};

fn configure() -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = EngineBuilder::new(EngineConfig::default());
    builder.add_plugin(AssetPlugin)?;
    builder.add_plugin(AudioPlugin::default())?;
    builder.add_plugin(GameplayAudioPlugin)?;
    let step = builder.world_mut().resource_mut::<AssetManager>()?
        .load::<Sound>("audio/step.wav")?;
    builder.world_mut().resource_mut::<SoundCues>()?.register(
        "footstep.stone",
        SoundCue {
            variants: vec![step],
            channel: AudioChannel::Effects,
            volume: 1.0,
            max_distance: 160.0,
        },
    )?;
    let _game = builder.build();
    Ok(())
}
```

Provide the referenced sound under the configured asset root. Play loaded
handles directly through `Audio::play`, using `AudioOptions` for channel,
gain, looping, position and fade-in. Playback IDs control individual voices:
`pause`, `resume`, `stop`, and `fade_out`. Master gain multiplies the selected
channel and instance gains. The configured instance limit includes paused
voices, music, ambience and both sides of a crossfade; reaching it returns an
error instead of dropping a sound.

`Audio::play_music` and `play_ambient` crossfade looping tracks.
`Soundtrack` chooses rules by scene, time of day, environment and priority.
Call `sync_world_soundtrack` whenever scene, clock or effective weather
changes to select music and ambience using the gameplay clock and weather;
the host supplies the scene and map. A change to a missing/unloaded asset or
an exhausted voice budget is reported. Crossfades need a spare voice.

Register named `SoundCue`s with one or more variants. Send `SoundEvent` for a
gameplay sound; `GameplayAudioPlugin` also forwards `InteractionSound` events.
Named animation frame events play matching cues. A `footstep` event uses the
entity's `FootstepSurface` to look for `footstep.<surface>`; games may call
`update_footstep_surface` after moving to read the current tile's `footstep`
string metadata. Unconfigured animation event names remain available to
other systems. Update the audio listener and moving emitters explicitly with
`set_listener` and `set_emitter`. Positional sounds are downmixed to mono,
panned in stereo, and linearly attenuated to silence at `max_distance`.

The plugin advances fades using real frame time; paused voices freeze their
own fades. If the application stops receiving frames (for example while
minimized), the audio device keeps playing but fades and event processing
resume only with the next frame. The audio system does not automatically
change the sandbox, manage game-specific scene rules, or track entity
positions. Repeated sounds and music are buffered in memory while looping.

## Game objects and transforms

Game objects are [entities](#entity-component-system) in a `World`; there is no
separate object type. The object components are `Transform2d` (the local
transform), `Parent`, `Children`, `Visibility`, `RenderLayer`, and `Sprite`.
A missing `Transform2d` counts as identity, a missing `Visibility` as visible,
and a missing `RenderLayer` as layer zero. `World::spawn_object` creates an
entity with a transform, and helpers such as `set_sprite`, `set_layer`, and
`set_parent` add and validate components.

```rust
use rust_game_engine::{Entity, Sprite, Transform2d, Vec2, World};

fn make_objects(sprite: Sprite) -> Result<(World, Entity), Box<dyn std::error::Error>> {
    let mut world = World::new();
    let parent = world.spawn_object(Transform2d {
        position: Vec2::new(40.0, 20.0),
        rotation: 0.5,
        ..Transform2d::default()
    })?;
    let child = world.spawn_object(Transform2d {
        position: Vec2::new(16.0, 0.0),
        ..Transform2d::default()
    })?;
    world.set_sprite(child, sprite)?;
    world.set_layer(child, 1)?;
    world.set_parent(child, Some(parent))?;
    Ok((world, parent))
}
```

Read components with `world.get::<Transform2d>(entity)`; it returns `None` for
a missing or stale entity. Use `set_transform`, `set_sprite`, `set_visible`, and
`set_layer` to edit an object. `set_parent(child, None)` detaches it.
Reparenting keeps the child's local transform, so its world position can
change. Cycles are rejected. `destroy(entity)` removes the entity and all
descendants and returns the number removed; previously held entities become
invalid (see generations below). Plain `despawn` removes only one entity.

Positions use X-right, Y-up world units; rotations are counterclockwise radians
and scale components must be positive. Local matrices apply scale, rotation,
then translation. World matrices compose all ancestors with the local matrix;
`world_transform` returns the full matrix because nested nonuniform scales and
rotations can produce shear. A sprite's own position, rotation, scale, size,
and pivot are relative to its object. Hidden parents hide all descendants;
`world_visible` includes ancestors.
Invalid transforms, cycles, and nonrepresentable composed matrices return errors.

In the render callback, set the camera and call `world.draw_sprites(scene)?`. Objects
draw on their individual layers, sorted by descending world Y of the object
origin within each layer; equal depths are ordered by entity. The sort covers
objects submitted by that call. To interleave them by Y with tilemaps, ordinary
sprites, or other worlds, also call `scene.set_y_sort(layer, true)` for
the relevant layers. This enables Y sorting for every world-space and
screen-space command on those layers, as described in the renderer API.
Imported map objects remain data; they are not automatically game objects.

## Character movement

`Character` is a component on an existing unparented entity, updated using fixed simulation
updates. `MovementInput::from_actions` reads the `up`, `down`, `left`, `right`,
and `run` actions from an active input context. Alternatively, construct input
with `MovementInput::new` from held and newly pressed vectors whose components
are between -1 and 1. X increases right and Y increases up.

```rust
use rust_game_engine::{ApplicationResult, Entity, Input, MovementInput, Time, World};

fn update_player(
    world: &mut World,
    player: Entity,
    input: &Input,
    time: &Time,
) -> ApplicationResult {
    let movement = MovementInput::from_actions(input, "gameplay")?;
    world.fixed_update_character(player, movement, time.fixed_delta())?;
    Ok(())
}
```

Attach the controller once with `world.add_character(entity, config)`.

Call this from `fixed_update_with_input`, with the five actions configured in
the active `gameplay` context. `MovementConfig` specifies walking and running
speeds in world units per second and acceleration in world units per second
squared. Diagonal input is normalized and velocity approaches the requested
speed. A released or reversed axis immediately drops its old velocity on the
next fixed update; with no direction held, the character stops without
coasting. `state()` reports idle, walking, or running, and facing is retained
when stopped. Movement uses held input: a tap pressed and released entirely
between fixed updates remains observable as a press but does not move the
character. The sandbox uses a faster acceleration than the library default.

`Character` offers `interpolated_position(alpha)` for smooth rendering
between fixed updates, at the cost of a fixed step of visual latency. The
sandbox instead renders the latest simulation position for responsiveness.
Fixed-step sampling and pixel rasterization can still add a small visible
delay. Externally changing a controlled object's position causes an
`OutOfSync` error; call `add_character` again to reposition it. To stop at walls,
call `fixed_update_character_with_tiles` instead (see Collision).

## Collision

Collision uses axis-aligned boxes (`Aabb`) in world units. A box includes its
minimum edges and excludes its maximum edges, so boxes that only touch do not
overlap. `Aabb::intersects`, `contains_point`, and `draw_debug` (an outline)
are the basic tools. A `Collider` is a component: a box attached to an entity with
`World::set_collider`: `offset` is its center relative to the entity's
world position and `size` its width and height. Colliders ignore rotation and
scale so they stay axis-aligned.

**Tiles.** A tile is solid when a tile in any layer has
`TileCollision::Solid`. `Tilemap` gains `is_solid`, `tiles_overlapping`,
`solid_tiles_overlapping`, `tile_bounds`, `world_bounds`, `sweep_axis`,
`move_and_collide`, and `raycast`. `move_and_collide` moves a box horizontally,
then vertically, and stops it at the face of the first wall in its path. It
examines every tile along the whole path, so fast movement cannot tunnel
through thin walls, and a box moves freely along a wall it only touches (it
slides). The map's edge is a wall. Only `Tilemap` is supported, not
`ChunkedTilemap`.

**Objects.** `CollisionWorld` tracks the colliders in a `World`. Call
`update(&objects)` after objects move; it returns `CollisionEvent`s with kind
`Enter` or `Exit` for pairs that started or stopped overlapping (including when
an object is destroyed). Pairs interact only if at least one is
`BodyKind::Dynamic` and each collider's `mask` includes the other's `layers`
(bit masks; bit 0 is layer 0). A `trigger` collider reports events and is
flagged on them (`CollisionEvent::trigger`); the engine does not push objects
apart, so blocking against objects is up to game code. Hidden objects still
collide.

**Queries.** `CollisionWorld` answers `query_rect`, `query_radius`, and
`raycast` (nearest hit with distance, point, and normal) as of the last
`update`, filtered by a layer mask. They use a `SpatialHash` as a broad phase:
a grid of buckets so only nearby objects are tested. `grid_ray_cells` lists the
cells a ray crosses in order and is also used by `Tilemap::raycast`.

```rust
use rust_game_engine::{Collider, CollisionWorld, Vec2, World};

fn check(world: &World, collisions: &mut CollisionWorld) {
    for event in collisions.update(world).unwrap() {
        println!("{:?} {:?} {:?}", event.kind, event.a, event.b);
    }
    let hit = collisions
        .raycast(Vec2::ZERO, Vec2::X, 100.0, u32::MAX)
        .unwrap();
    println!("{hit:?}");
}
# let _ = Collider::new(Vec2::ZERO, Vec2::ONE);
```

In the sandbox, press K in camera mode (with the player enabled with B) to
turn on collision: the player is stopped by solid tiles and the map edge, and
colliders and solid tiles are outlined (red tiles; green dynamic, blue static,
yellow trigger). Walking into the yellow zone logs enter and exit events.

## Sprite animation

An `AnimationClip` is a list of `AnimationFrame`s (a texture region, a duration
and optional event names) that either loops or plays once. An `Animator` plays
one clip: `update(delta)` advances it and returns `AnimationEvent`s (`Frame`
for named per-frame events, `Looped`, and `Finished`). A non-looping clip holds
its last frame. `set_speed` scales playback (0 pauses).

Clips are grouped into named states in an `AnimationSet`, one clip per facing
`Direction`. A missing direction uses the mirrored opposite (drawn with
`flip_x`), then the nearest cardinal direction, then any clip. An
`AnimationController` picks the state and direction:

- `play_movement(MovementState, facing)` maps idle, walking, and running to the
  `idle`, `walk`, and `run` states (`run` falls back to `walk`, `walk` to
  `idle`). The facing comes from `Character::facing`, so an idle character keeps
  looking the way it last moved.
- Turning within a state keeps the cycle position, so walking stays smooth.
- While a one-shot (non-looping) state is playing, lower-priority requests are
  ignored. When it ends it moves to its `next` state. `force` ignores priority.
- `apply_to_sprite` copies the current frame and mirroring onto a `Sprite`.

A `CompositeAnimator` adds `SpriteLayer`s (clothing, equipment, a hat) that use
the same state names as the base. Each layer samples its own clip at the same
fraction of the cycle as the base, so layers stay in step even with different
frame counts. Give an entity a `CompositeAnimator`, then
`World::spawn_animation_layers` makes child entities for the layers, and the
`play_movement_animations` and `update_animations(delta)` systems choose and
advance every animator and copy frames onto sprites; disabled layers are hidden.

`AnimationSet::load` reads a TOML file (see [player.toml](assets/player.toml)):

```toml
image = "player.png"   # relative to the file
frame_size = [16, 16]

[states.walk]
priority = 1
frame_duration = 0.12  # default for frames without their own duration
looping = true
next = "idle"          # state to enter when a non-looping clip ends

[states.walk.directions]
down = [[1, 0], { cell = [2, 0], duration = 0.2, events = ["footstep"] }]
```

Frames are `[column, row]` cells of `frame_size` pixels. In the sandbox, with the
player enabled (B in camera mode), the character animates while walking and
running, F plays a one-shot wave, and H toggles a hat overlay. Footstep events
are logged at debug level. The sheets are generated placeholder art.

## Game loop and time

Each frame runs variable `update`, zero or more `fixed_update` callbacks, then
`render`. Existing `update(Duration)` implementations receive the clamped,
scaled simulation delta. Override `update_with_time(&mut Time)` instead when
you need the complete time resource; its default implementation calls
`update`. A frame admits at most 250 ms of active real time, then applies the
simulation scale. Fixed updates use a 16,666,666 ns step (approximately 60 Hz)
and run at most five times per frame. Excess whole steps are dropped, while
the fractional remainder is kept for interpolation.

The render callback receives an interpolation factor from zero up to, but not
including, one. Applications maintain their own previous and current fixed
states; use `interpolate(previous, current, alpha)` for numeric values, or
interpolate complex states field by field. The engine draws the most recent
scene when the window receives a redraw event.

For example, an application could implement these callbacks:

```rust
use rust_game_engine::{interpolate, Application, ApplicationResult, Time};

struct MovingObject {
    previous: f64,
    current: f64,
}

impl Application for MovingObject {
    fn fixed_update(&mut self, time: &Time) -> ApplicationResult {
        self.previous = self.current;
        self.current += 10.0 * time.fixed_delta().as_secs_f64();
        Ok(())
    }

    fn render(&mut self, _time: &mut Time, alpha: f64) -> ApplicationResult {
        let _position_to_draw = interpolate(self.previous, self.current, alpha);
        // Use this position when building a scene in render_scene.
        Ok(())
    }
}
```

`Time::real_elapsed()` and `real_delta()` use a monotonic clock and include
time spent minimized; `delta()` and `elapsed()` are clamped, scaled simulation
time and exclude minimized time. `fixed_elapsed()` counts completed fixed
steps, and `dropped_fixed_time()` counts whole steps discarded by the catch-up
limit. `frames_per_second()` is the instantaneous rate from the real delta,
not an average or a measured GPU presentation rate.

Use `set_paused(true)` to skip variable and fixed simulation updates while
continuing the render callback. Use `set_scale()` for a finite nonnegative
simulation-time multiplier. Changes take effect on the next frame, so the
render callback can also resume a paused simulation. A scale of zero produces
zero simulation delta but does not suppress variable callbacks; use pause to
skip them. Real-time timers can advance in `render` while simulation is paused.

`Timer::once`, `Timer::repeating`, and `Cooldown::new` take nonzero durations.
Advance them explicitly with `time.delta()` for simulation time or
`time.real_delta()` for real time. A repeating timer's `tick` returns the number
of completions and retains the fractional remainder. A cooldown starts ready,
and `trigger()` succeeds only when it is ready. As no frames run while the
window is minimized, real-time timers observe that elapsed time on the first
frame after restoration.

## Input

Bindings are optional. Define named contexts and their initial priority stack
in the engine TOML file. Key names represent physical positions, not typed
characters; for example, `KeyW` refers to that physical key regardless of
keyboard layout.

```toml
[input]
active_contexts = ["gameplay", "menu"]

[input.contexts.gameplay.actions]
jump = ["Space", "KeyW"]

[input.contexts.gameplay.axes.horizontal]
negative = ["KeyA", "ArrowLeft"]
positive = ["KeyD", "ArrowRight"]

[input.contexts.menu.actions]
confirm = ["Space"]
```

The last active context has highest priority. An action is held while any of
its keys is held; its pressed and released edges describe changes to that
aggregate state. A digital axis returns -1, 0, or 1, with opposite directions
canceling. `set_context`, `push_context`, and `pop_context` allow bindings
and active contexts to change at runtime. Pushing an unknown or already active
context returns an error; replacing bindings does not synthesize new edges.

Override the input-aware callbacks when input is needed. Their default
implementations call the existing callbacks, so existing applications continue
to work.

```rust
use rust_game_engine::{Application, ApplicationResult, Input, KeyCode, Time};

struct Game;

impl Application for Game {
    fn update_with_input(&mut self, _time: &mut Time, input: &mut Input) -> ApplicationResult {
        // Higher-priority contexts get the first opportunity to consume input.
        if input.consume_action("menu", "confirm")?.pressed {
            // Handle menu confirmation.
        }
        let _move_x = input.axis("gameplay", "horizontal")?;
        let _space_held = input.key_held(KeyCode::Space);
        Ok(())
    }

    fn fixed_update_with_input(&mut self, _time: &Time, input: &mut Input) -> ApplicationResult {
        // Consumption is separate in each fixed update.
        input.consume_action("menu", "confirm")?;
        if input.action("gameplay", "jump")?.pressed {
            // Apply a jump in the fixed simulation.
        }
        Ok(())
    }
}
```

The example assumes both contexts from the TOML are active. Consumption is
explicit: process contexts highest-first and use `consume_action`,
`consume_axis`, or `consume_button` to hide their bound buttons from lower
contexts. Raw `key_*`, `mouse_*`, and `gamepad_*` queries bypass consumption.
Action edges are computed from all bound keys before consumption, then hidden
if the key responsible for the edge was consumed. Consumption in variable
update is shared with render; fixed updates have separate consumption state.

Variable update and `render_with_input` see the same frame transitions.
Fixed transitions accumulate across frames without a fixed update and are
delivered only to the first fixed update; held state remains available in
subsequent updates. Fixed transitions received while simulation is paused or
the window is minimized are discarded, while render can still read frame input
when simulation is paused. Losing focus resets held state and reports releases.
Key repeats are available separately from presses.

Mouse positions and movement are available in physical and logical pixels;
scroll events retain their line or pixel units. Logical movement and pixel
scroll use the DPI scale at event time. The cursor position becomes unknown
when it leaves the window or the DPI changes until the next movement event.
Use `WindowHandle::set_cursor_visible(false)` to request a hidden cursor.

`gilrs` supplies controller IDs, button transitions, and axis values via the
`gamepad_*` methods. Controller input is ignored while the window is unfocused
and held state is synchronized on focus regain. Controller buttons may be
routed using `InputButton::Gamepad`; named action and axis bindings currently
support keyboard keys only. Controller initialization errors are returned by
`Engine::new`.

The engine uses the `log` facade without installing a global logger; the
application chooses and initializes one. The sandbox uses `env_logger`, with
`info` as the default level. Set `RUST_LOG` to control the level, for example
`$env:RUST_LOG = "debug"` in PowerShell.

Fallible engine operations return `EngineResult<T>` with an `EngineError`;
errors retain underlying sources where available and relevant paths. Propagate
errors to the application boundary rather than silently falling back or logging
them multiple times. The sandbox reports errors to standard error and exits
unsuccessfully.

## Lighting and visual effects

Lighting and post-processing are opt-in per `RenderScene`. With either enabled,
the engine renders the world into an intermediate target, builds a lightmap,
and composites it before drawing screen-space commands. Screen-space UI is
therefore unaffected by lighting and color grading and is drawn above the
world, regardless of cross-space layer numbers. Without either effect, the
existing combined draw ordering remains unchanged.

```rust
use std::time::Duration;
use rust_game_engine::{
    LightFlicker, LightSource, Lighting, PointLight, PostProcess, RenderScene, Vec2,
};

fn light_scene(scene: &mut RenderScene, elapsed: Duration) -> Result<(), Box<dyn std::error::Error>> {
    let mut lighting = Lighting::new([0.3, 0.3, 0.4])?;
    lighting.add_light(LightSource {
        position: Vec2::new(32.0, 24.0),
        light: PointLight {
            radius: 48.0,
            intensity: 1.0,
            color: [1.0, 0.8, 0.5],
            shadows: false,
            flicker: Some(LightFlicker { amount: 0.2, frequency: 3.0, phase: 0.0 }),
        },
        time: elapsed,
    })?;
    scene.set_lighting(lighting);
    scene.set_post_process(PostProcess::new([1.0; 3], 0.0, 0.15)?);
    Ok(())
}
```

Attach `PointLight` components to transformed entities and call
`Lighting::add_world_lights` to collect them. `LightOccluder` supplies optional
axis-aligned world-space shadow blockers; each light chooses whether to cast
shadows. A frame accepts at most 16 lights and 32 occluders, returning an error
when those limits are exceeded. Lighting uses radial attenuation and clamps
the combined lightmap to the supported color range.

`DayNightLighting` interpolates `AmbientKey` colors over a 1,440-minute day,
including across midnight. The application must sample it using its game clock
and submit the resulting ambient color each frame. The built-in
`PostProcess` shader supports tint, grayscale, and vignette, not arbitrary
custom shaders. With post-processing but no lighting, the world is fully lit.

`EmitterDefinition::load` or the asset manager loads validated TOML emitter
definitions; `EmitterDefinition::rain()` and `snow()` provide presets. Create
a `ParticleEmitter` with a position and seed, call `set_wind` for additional
acceleration, then update and draw it from the application:

```rust
use std::time::Duration;
use rust_game_engine::{DrawOptions, EmitterDefinition, ParticleEmitter, RenderScene, Vec2};

fn make_rain() -> Result<ParticleEmitter, Box<dyn std::error::Error>> {
    Ok(ParticleEmitter::new(EmitterDefinition::rain(), Vec2::new(0.0, 100.0), 42)?)
}

fn update_rain(
    rain: &mut ParticleEmitter,
    scene: &mut RenderScene,
    delta: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    rain.set_wind(Vec2::new(15.0, 0.0))?;
    rain.update(delta)?;
    rain.draw(scene, DrawOptions::default())?;
    Ok(())
}
```

Particles use a bounded reusable pool, seeded random positions and velocities,
and interpolated size and color. The update advances existing particles before
spawning new ones; spawns beyond pool capacity are dropped. Particles render
as colored squares. Weather does not automatically create emitters: the
application selects, positions, updates, and draws them.

`WaterEffect` is an optional sprite UV wave; advance its phase explicitly and
assign it to a sprite. `EnvironmentalMotion` provides a time-based offset for
foliage or other sprites. `Tween` and `Easing` drive scalar transitions;
`CameraShake`, `SpriteFlash`, `FloatingText`, and `ScreenOverlay` provide
reusable timed effects. Overlays can represent fog, flashes, or screen fades.
The application updates these effects, applies or draws them, and removes
finished effects as appropriate. Apply camera shake to the base camera each
frame rather than accumulating offsets.

These features are not automatically connected to game time, weather, gameplay
events, or the sandbox; applications decide when and where to use them.

## Saving foundations

The gameplay crate provides a host-controlled, versioned save store. Assign a
`PersistentId` component to each entity the game wants to save; runtime ECS
entity numbers are not persistent. `capture_entities` captures world position,
inventories, NPC and world-object state, lifecycle, processing stations, and
statistics on those entities. It does not infer which entities should persist.
The host captures the clock, flags, map changes, stable references, and any
game-specific components or resources explicitly:

```rust
use gameplay::{capture_entities, GameClock, GameState, SaveData, SaveError, SaveMetadata};
use rust_game_engine::World;

fn snapshot(
    world: &World,
    clock: &GameClock,
    flags: &GameState,
    metadata: SaveMetadata,
) -> Result<SaveData, SaveError> {
    let mut save = SaveData::new(metadata);
    save.entities = capture_entities(world)?;
    save.clock = Some(clock.snapshot());
    save.flags = flags.clone();
    save.validate()?;
    Ok(save)
}
```

`SaveStore::new` takes a game-selected save directory. Create a `SaveSlot`
using letters, numbers, underscores, or hyphens, then call `save` and `load`.
Writes use a synced temporary file and same-directory rename; the previous
valid primary is retained as a backup. A per-slot file lock coordinates
cooperating processes. A checksum detects accidental damage, not malicious
tampering. Unsupported versions, invalid data, I/O errors, and corrupt saves
are reported. The store will not overwrite a corrupt primary: call
`load_backup` to inspect the backup and `restore_backup` to explicitly
recover it. Lock files remain in the save directory. Directory metadata is
not explicitly synced, so crash durability depends on the platform and
filesystem.

The store keeps unresolved entity references and unknown component/resource
payloads. Before restoration, use `missing_content` and `validate_items` to
identify missing or incompatible definitions; missing tiles are reported when
`MapSnapshot::apply_tiles` is attempted. The host must retain unresolved
snapshots if it allows a partial load and later save, rather than replacing
them with only the currently instantiated entities. Migrations can be
registered for older formats, one version at a time; there is no implicit
conversion from unrelated save files.

To restore, the host loads the original map and game definitions, applies
`MapSnapshot::apply_tiles`, creates entities with the existing `restore_npc`
and `restore_objects` APIs or its own constructors, assigns `PersistentId`s,
and resolves references with `persistent_entities`. Restore the clock with
`GameClock::restore`, copy the chosen inventories and statistics, and call
`reserve_unique_item_ids` before creating new unique items. Recreate transient
rendering, audio, event, and UI state separately. The host should construct a
new world before switching away from the current one, so a failed restoration
does not partially change the active game.

`Autosave` is a host-driven timer; acknowledge it only after a successful save.
`build_save_menu` builds slot rows, metadata, new-game and confirmation
actions, and a host-supplied progress label. The host owns the confirmation
state, performs save/load/delete operations, and connects actions to its screen
stack. Storage is synchronous; progress callbacks report stages but do not
keep a blocked UI responsive. No sandbox save flow is wired up.

Quest, skill, relationship, collection, and other game-specific state is not
automatically captured or reconstructed; applications need their own
serializable snapshots and restoration logic in `resources` or `components`.
Map removal, entity creation, missing-content substitution, and reference
resolution likewise require host-specific integration.

## Debugging and inspection

These developer tools are opt-in. Do not expose a developer console in a
production build unless the game deliberately wants players to execute its
commands. No debug UI or keyboard shortcut is installed in the sandbox.

`DebugDraw` submits world-space outlines on a caller-selected layer. Its
`tiles`, `entities`, `aabb`, `camera`, `lights`, `circle`, and `path` methods
cover grids, transformed sprite bounds, collider boxes, cameras, light radii,
shadow blockers, and arbitrary paths. Gameplay additionally provides
`draw_debug_interactions` and `draw_debug_path`. Choose a suitable line
thickness for world units and submit the geometry every frame. Debug geometry
uses the normal world render pipeline, including lighting and post-processing;
screen-space UI is still drawn above it. `tiles` caps each request at 4096
cells, so pass a visible subset for large maps.

`DebugMetrics::sample` collects real FPS and frame time, entity and component
counts, and optionally render statistics, tracked asset count, system timings,
and a host-provided memory estimate. `build_overlay` creates a UI panel using
the current theme; the host places, refreshes, and removes it. Asset count is
the asset manager's tracked entry count, including pending and failed loads.
Memory is not measured automatically. Enable `Schedule::set_profiling` or
`Game::set_system_profiling` to collect CPU system execution times. Timings
exclude conditions and GPU execution, and represent the latest schedule run.

`Console::register_engine_commands` adds `spawn <x> <y>`,
`teleport <index:generation> <x> <y>`, `pause`, `resume`, and `step`.
Spawn creates a basic object rather than a game-specific prefab. Teleporting a
character resets its velocity and interpolation without testing collisions.
`gameplay::register_gameplay_debug_commands` adds
`grant <persistent_id> <item_id> <quantity>`, `time_skip <minutes>` (up to
1440), and `flag <name>`. These require the appropriate gameplay resources and,
for `grant`, a unique persistent entity ID and inventory. Grant accepts one
valid stack and fails without changing the inventory if it cannot fit.
`Console::register` accepts custom handlers. Arguments support quotes and
backslash escapes; parse and command errors are returned and appear in the
bounded output log. `history` and `autocomplete` expose data for the host to
implement keyboard navigation/completion.

`ConsoleView::build` creates a panel with recent output and a text input;
pass widget events to `handle_events` and rebuild the panel to show new output.
`Inspector` lists component types through `World::registry`, and the world
exposes resource names. Register explicit component/resource readers and
validated editors for values that are safe to inspect or modify.
`InspectorView::build` lists entities, attached types, registered values, and
pause/step buttons; its actions are delivered to the host, which applies
selection and time changes. Edits are applied through `Inspector::edit`; the
panel does not create generic editing widgets for arbitrary Rust types.

`Time::request_step` requires a paused clock and schedules one variable update
and one fixed update at the next frame, remaining paused afterward. Repeated
requests before that frame coalesce. A debugger must still process its own
input while paused: ordinary game frame systems do not run during a pause.
`EngineBuilder::add_debug_hook` runs before every render, including paused
frames, and receives the world, time, and input for this purpose. When executing
the console's time commands from that hook, use `world.lend_resource(time,
|world| console.execute(world, command))` so the commands see the live clock.
Games must update debugger UI and handle its events in that hook (or their own
`Application::render_scene`), without also advancing ordinary gameplay UI
twice. Window minimization still suspends the engine's frame loop.

## Editor (early foundation)

Run `cargo run -p editor`. Enter a project directory and choose **Create
project** or **Open project**. A project stores its settings in
`.game-editor.toml` and reads content from its `assets` directory. To use the
repository's example scene, create a project in the repository root, enter
`scenes/meadow.toml`, and open the scene. Creating a project will not replace
an existing settings file.

The scene hierarchy supports adding and deleting nodes, nested prefabs,
undo/redo, and editing a selected node's prefab TOML (including its components).
Apply or discard text edits before changing selection. Scene saves use a
temporary file and refuse to overwrite externally modified files. Camera pan
and zoom can be persisted with **Save settings**.

The viewport uses the engine's sprite renderer and built-in prefab components.
Drag to pan and use the zoom control. Reload preview to pick up changed asset
files; errors, including unregistered game-specific components, are shown in
the viewport. Lighting, post-processing, and legacy geometry are not supported
by the offscreen renderer. This is not yet a play mode: it does not run game
systems. Tilemap editing, specialized asset/gameplay editors, and the remaining
Chapter 37 features are not implemented yet.

## Content packs and scripts

The gameplay crate provides opt-in pack loading. Put each pack in its own
directory under a shared packs directory, with a `pack.toml` such as:

```toml
id = "orchard"
version = "1.0.0"
schema_version = 1
script_api_version = 1

[dependencies]
base_pack = "^1.0"

[content]
items = ["items.toml"]
recipes = ["recipes.toml"]
dialogues = ["dialogue.toml"]
maps = ["maps/orchard.json"]
characters = ["characters/gardener.toml"]
patches = ["patches.toml"]
scripts = ["scripts/behavior.rhai"]
```

Omit dependencies or file lists that do not apply. Pack IDs use lowercase
letters, digits, and underscores. Content IDs use the pack ID followed by
dot-separated lowercase segments, such as `orchard.apple`; item, recipe, and
dialogue files use the existing `[[items]]`, `[[recipes]]`, and `[[dialogues]]`
formats, with fully qualified IDs. Dependencies use semver requirements.
`PackSet::discover` checks versions and dependencies and orders enabled packs
deterministically. `ModSettings` stores disabled IDs and game-defined
configuration; `load` and `save` persist it. The game decides how to present
enable/disable controls and pass configuration to scripts.

`load_pack_content` validates and atomically updates the supplied item, recipe,
and dialogue registries. It reports duplicate IDs and returns canonical map and
character file paths keyed by pack ID and file stem. The host must load those
files and construct NPC definitions; existing NPC definitions are code-backed.
The loader also validates recipe item references.

A patch file has one or more entries like:

```toml
[[patches]]
kind = "item"                 # item, recipe, or dialogue
target = "base_pack.apple"
path = "name"                 # dot-separated table keys
op = "set"                    # set or remove
value = "Red apple"           # omit for remove
```

Patching another pack's definition requires a direct dependency. A patch can
also target a preexisting host definition. Overlapping edits by different packs
are reported as conflicts, IDs cannot be patched, and array indexing is not
supported. A failed load leaves all three registries unchanged.

The host can create `ScriptRuntime::load(&packs)`, subscribe a script ID such
as `orchard.behavior` to an event, then call `dispatch` with that event and a
string-to-string context. For example, `scripts/behavior.rhai` might contain:

```rhai
fn on_event(event, context) {
    if event == "interaction" {
        [#{ type: "set_flag", name: "orchard.visited", value: true },
         #{ type: "emit", name: "orchard.sparkle" }]
    } else {
        []
    }
}
```

The host can pass the returned actions to `apply_script_actions`; it applies
flag and variable changes atomically and returns emitted event names for the
host to handle. Scripts cannot directly mutate the world. For interactions,
subscribe to `interaction` and pass performed events to
`dispatch_script_interaction`, then apply the returned actions. The host must
read and forward those events.

For item behavior, subscribe a script to an event, wrap the runtime in an
`Arc`, and register `ScriptItemHandler::new(runtime, event, consumed)` in
`ItemBehaviors` under the custom action name used by the item. Install a
`GameState` resource and register `ScriptMessage` events on the world first.
The handler runs the script during use, applies flag and variable changes, and
sends messages for the host to handle. Runtime and parse errors are returned
with script context.

Rhai is initialized without filesystem, process, network, module-import,
dynamic-eval, or sleep functions. Each invocation has a 20,000-operation limit;
source size, call depth, expression depth, variables, functions, strings,
arrays, and maps are also bounded. These in-process limits are not an OS-level
security sandbox or a guarantee against all resource exhaustion; use process
isolation for untrusted mods requiring a stronger boundary.

`PackSet::record_in_save` stores exact enabled versions in the reserved save
resource `rust_game_engine.mod_packs`. `check_save` reports missing or changed
packs without modifying the save; `None` means no pack list was recorded. The
host must present the report and choose whether to continue restoring a save.
