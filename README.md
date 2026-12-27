# gpui-d3-graph

 <img width="909" height="790" alt="image" src="https://github.com/user-attachments/assets/08c2d670-d0a9-44e3-8147-e8371aaba252" />

A force directed graph view for [gpui](https://www.gpui.rs/), modelled on [d3-force](https://github.com/d3/d3-force).

You supply labelled items and the links between them. The crate sets the initial positions, runs the simulation, draws the graph and handles the camera.

## Example

```sh
cargo run --release --example force_graph
```

See [`examples/force_graph.rs`](examples/force_graph.rs) for the full program, including how to open the window.

## Usage

Implement `Labeled` for your item type, then create a `ForceGraph` entity:

```rust
use gpui::{Context, SharedString, rgb};
use gpui_d3_graph::{ForceGraph, GraphStyle, Labeled};
use uuid::Uuid;

struct Note {
    title: SharedString,
}

impl Labeled for Note {
    fn label(&self) -> SharedString {
        self.title.clone()
    }
}

fn build_graph(cx: &mut Context<ForceGraph>) -> ForceGraph {
    let rust = Uuid::new_v4();
    let traits = Uuid::new_v4();
    let nodes = [
        (rust, Note { title: "Rust".into() }),
        (traits, Note { title: "Traits".into() }),
    ];
    let links = [(rust, vec![traits])];

    let mut graph = ForceGraph::new(GraphStyle {
        vertex_color: rgb(0x89b4fa).into(),
        edge_color: rgb(0x585b70).into(),
        label_color: rgb(0xcdd6f4).into(),
        font_family: "Helvetica".into(),
    });
    graph.set_data(nodes, links, cx);
    graph
}
```

Create it with `cx.new(build_graph)` and add the entity as a child of your view. It fills its parent and draws no background or border of its own.

- `set_data` replaces the graph and restarts the layout. Links to unknown ids are ignored.
- `set_style` changes colours and font, for example when your theme changes.

## Controls

| Input | Action |
|---|---|
| Drag | Pan |
| Scroll or pinch | Zoom |

The camera fits the whole graph until you pan or zoom. `set_data` turns fitting back on.

## Options

Pass options before calling `set_data`:

```rust
use gpui_d3_graph::{ForceGraph, ForceGraphOptions, GraphStyle, LabelVisibility};

fn graph_with_labels(style: GraphStyle) -> ForceGraph {
    ForceGraph::new(style).with_options(ForceGraphOptions {
        labels: LabelVisibility::Always,
        ..Default::default()
    })
}
```

| Field | Default | Meaning |
|---|---|---|
| `simulation` | `SimulationOptions::default()` | Cooling, damping and initial spacing |
| `labels` | `AboveZoom(0.55)` | `Always`, `Never` or above a zoom level |
| `label_fade_duration` | 200 ms | Time for labels to fade in or out |
| `edge_width` | 1.5 | Line width in pixels at zoom 1 |
| `camera_ease_duration` | 400 ms | Time to move to the final fit |

## Forces

The default forces are link, many-body repulsion scaled to node size, centering and collision. `with_forces` replaces all of them. Its closure receives the mean node radius:

```rust
use gpui_d3_graph::{
    ForceGraph, GraphStyle,
    forces::{CenterForce, CollideForce, LinkForce, ManyBodyForce},
};

fn graph_with_forces(style: GraphStyle) -> ForceGraph {
    ForceGraph::new(style).with_forces(|_mean_radius| {
        vec![
            Box::new(LinkForce::default()),
            Box::new(ManyBodyForce::default()),
            Box::new(CenterForce::default()),
            Box::new(CollideForce::default()),
        ]
    })
}
```

You can also implement the `forces::Force` trait. To run a layout without drawing it, use `simulation::Simulation` directly.

## License

[MIT](LICENSE)
