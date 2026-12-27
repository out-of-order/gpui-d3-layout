use crate::forces::{CenterForce, CollideForce, Force, LinkForce, ManyBodyForce};
use crate::simulation::{Graph, Node, Simulation, SimulationOptions};
use gpui::{
    Bounds, Context, Font, FontFeatures, FontStyle, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Path,
    PathBuilder, PinchEvent, Pixels, Point, Render, ScrollWheelEvent, ShapedLine, SharedString,
    Size, Styled, TextAlign, TextRun, TextSystem, Window, canvas, div, fill, px,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// A value that can be shown as a node of a [`ForceGraph`].
pub trait Labeled {
    /// The text drawn under the node.
    fn label(&self) -> SharedString;
}

/// Colours and font used to draw a [`ForceGraph`].
#[derive(Clone, Debug)]
pub struct GraphStyle {
    pub vertex_color: Hsla,
    pub edge_color: Hsla,
    pub label_color: Hsla,
    pub font_family: SharedString,
}

/// When node labels are drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LabelVisibility {
    Always,
    Never,
    AboveZoom(f32),
}

/// Behaviour of a [`ForceGraph`].
#[derive(Clone, Debug)]
pub struct ForceGraphOptions {
    pub simulation: SimulationOptions,
    pub labels: LabelVisibility,
    pub label_fade_duration: Duration,
    pub edge_width: f32,
    pub camera_ease_duration: Duration,
}

impl Default for ForceGraphOptions {
    fn default() -> Self {
        Self {
            simulation: SimulationOptions::default(),
            labels: LabelVisibility::AboveZoom(0.55),
            label_fade_duration: Duration::from_millis(200),
            edge_width: 1.5,
            camera_ease_duration: Duration::from_millis(400),
        }
    }
}

type ForceFactory = Box<dyn Fn(f32) -> Vec<Box<dyn Force>>>;

struct GraphScene {
    node_ids: Vec<Uuid>,
    labels: Rc<[SharedString]>,
    edges: Rc<[(usize, usize)]>,
    positions: Rc<[Point<f32>]>,
    label_half_widths: Rc<[f32]>,
}

impl GraphScene {
    fn new(simulation: &Simulation) -> Self {
        let graph = &simulation.graph;
        let mut node_ids: Vec<Uuid> = graph.nodes.keys().copied().collect();
        node_ids.sort_unstable();
        let index_of: HashMap<Uuid, usize> = node_ids
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index))
            .collect();
        let labels = node_ids
            .iter()
            .filter_map(|id| graph.nodes.get(id))
            .map(|node| node.label.clone())
            .collect();
        let label_half_widths = node_ids
            .iter()
            .filter_map(|id| graph.nodes.get(id))
            .map(|node| (node.radius - LABEL_PADDING - VERTEX_RADIUS).max(0.0))
            .collect();
        let edges = graph
            .adjacency_list
            .iter()
            .flat_map(|(source, targets)| {
                let index_of = &index_of;
                targets.iter().filter_map(move |target| {
                    Some((*index_of.get(source)?, *index_of.get(target)?))
                })
            })
            .collect();
        let mut scene = Self {
            node_ids,
            labels,
            edges,
            positions: Rc::from([]),
            label_half_widths,
        };
        scene.update_positions(simulation);
        scene
    }

    fn update_positions(&mut self, simulation: &Simulation) {
        self.positions = self
            .node_ids
            .iter()
            .filter_map(|id| simulation.graph.nodes.get(id))
            .map(|node| node.position)
            .collect();
    }
}

struct LabelCache {
    labels: Rc<[SharedString]>,
    font_size: Pixels,
    color: Hsla,
    font: Font,
    lines: Vec<Option<ShapedLine>>,
}

impl LabelCache {
    fn new(labels: Rc<[SharedString]>, font_size: Pixels, color: Hsla, font: Font) -> Self {
        let lines = std::iter::repeat_with(|| None).take(labels.len()).collect();
        Self {
            labels,
            font_size,
            color,
            font,
            lines,
        }
    }

    fn is_valid_for(
        &self,
        labels: &Rc<[SharedString]>,
        font_size: Pixels,
        color: Hsla,
        font: &Font,
    ) -> bool {
        Rc::ptr_eq(&self.labels, labels)
            && self.font_size == font_size
            && self.color == color
            && &self.font == font
    }

    fn line(&mut self, index: usize, window: &Window) -> Option<&ShapedLine> {
        let label = self.labels.get(index)?;
        let slot = self.lines.get_mut(index)?;
        if slot.is_none() {
            let run = TextRun {
                len: label.len(),
                font: self.font.clone(),
                color: self.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            *slot = Some(window.text_system().shape_line(
                label.clone(),
                self.font_size,
                &[run],
                None,
            ));
        }
        slot.as_ref()
    }
}

struct CameraEase {
    start_time: Instant,
    start_center: Point<f32>,
    start_zoom: f32,
}

/// A force directed graph view that lays out, draws, pans and zooms its own nodes.
pub struct ForceGraph {
    style: GraphStyle,
    options: ForceGraphOptions,
    forces: ForceFactory,
    simulation: Simulation,
    scene: GraphScene,
    label_cache: Rc<RefCell<Option<LabelCache>>>,
    pan: Point<f32>,
    zoom: f32,
    auto_fit: bool,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    camera_ease: Option<CameraEase>,
    label_visibility: f32,
    label_fade_frame: Option<Instant>,
    is_panning: bool,
    last_mouse_pos: Point<Pixels>,
}

impl ForceGraph {
    /// Creates an empty graph. Fill it with [`ForceGraph::set_data`].
    pub fn new(style: GraphStyle) -> Self {
        let mut simulation = Simulation::new(Graph {
            nodes: HashMap::new(),
            adjacency_list: HashMap::new(),
        });
        simulation.stop();
        let scene = GraphScene::new(&simulation);
        Self {
            style,
            options: ForceGraphOptions::default(),
            forces: Box::new(default_forces),
            simulation,
            scene,
            label_cache: Rc::new(RefCell::new(None)),
            pan: Point::default(),
            zoom: MAX_FIT_ZOOM,
            auto_fit: true,
            canvas_bounds: Rc::new(Cell::new(None)),
            camera_ease: None,
            label_visibility: 0.0,
            label_fade_frame: None,
            is_panning: false,
            last_mouse_pos: Point::default(),
        }
    }

    /// Replaces the default options. Call it before [`ForceGraph::set_data`].
    pub fn with_options(mut self, options: ForceGraphOptions) -> Self {
        self.options = options;
        self
    }

    /// Replaces the default forces. `factory` receives the mean node radius and
    /// is called on every [`ForceGraph::set_data`].
    pub fn with_forces(mut self, factory: impl Fn(f32) -> Vec<Box<dyn Force>> + 'static) -> Self {
        self.forces = Box::new(factory);
        self
    }

    /// Changes the colours and font used from the next frame on.
    pub fn set_style(&mut self, style: GraphStyle) {
        self.style = style;
    }

    /// Replaces the graph and restarts the layout. Links are given per source
    /// node, and links to unknown ids are ignored.
    pub fn set_data<T: Labeled>(
        &mut self,
        nodes: impl IntoIterator<Item = (Uuid, T)>,
        links: impl IntoIterator<Item = (Uuid, Vec<Uuid>)>,
        cx: &mut Context<Self>,
    ) {
        let font = label_font(&self.style.font_family);
        let text_system = cx.text_system();
        let nodes: HashMap<Uuid, Node> = nodes
            .into_iter()
            .map(|(id, value)| {
                let label = value.label();
                let radius = Self::label_radius(text_system.as_ref(), &font, &label);
                let node = Node {
                    position: Point::default(),
                    velocity: Point::default(),
                    label,
                    radius,
                };
                (id, node)
            })
            .collect();
        let mut adjacency_list: HashMap<Uuid, Vec<Uuid>> =
            nodes.keys().map(|id| (*id, Vec::new())).collect();
        for (source, targets) in links {
            if let Some(known_targets) = adjacency_list.get_mut(&source) {
                known_targets.extend(targets.into_iter().filter(|id| nodes.contains_key(id)));
            }
        }
        let mean_radius =
            nodes.values().map(|node| node.radius).sum::<f32>() / nodes.len().max(1) as f32;
        let graph = Graph {
            nodes,
            adjacency_list,
        };
        let mut simulation = Simulation::with_options(graph, self.options.simulation.clone());
        simulation.forces = (self.forces)(mean_radius);
        self.simulation = simulation;
        self.scene = GraphScene::new(&self.simulation);
        self.auto_fit = true;
        self.zoom = MAX_FIT_ZOOM;
        self.camera_ease = None;
        self.label_visibility = 0.0;
        self.label_fade_frame = None;
        cx.notify();
    }

    fn advance(&mut self, window: &mut Window) {
        if !self.simulation.should_stop {
            self.simulation.tick();
            self.scene.update_positions(&self.simulation);
            window.request_animation_frame();
        }
    }

    fn label_font_size(node_scale: f32) -> Pixels {
        let font_size = LABEL_FONT_SIZE * node_scale;
        let step = (font_size.ln() / LABEL_FONT_SIZE_STEP.ln()).round();
        px(LABEL_FONT_SIZE_STEP.powf(step))
    }

    fn prepare_label_cache(&self, font_size: Pixels, color: Hsla, font_family: &SharedString) {
        let font = label_font(font_family);
        let Ok(mut label_cache) = self.label_cache.try_borrow_mut() else {
            return;
        };
        let is_valid = label_cache
            .as_ref()
            .is_some_and(|cache| cache.is_valid_for(&self.scene.labels, font_size, color, &font));
        if !is_valid {
            *label_cache = Some(LabelCache::new(
                self.scene.labels.clone(),
                font_size,
                color,
                font,
            ));
        }
    }

    fn label_radius(text_system: &TextSystem, font: &Font, label: &SharedString) -> f32 {
        let font_id = text_system.resolve_font(font);
        let width: f32 = label
            .chars()
            .filter_map(|ch| text_system.advance(font_id, px(LABEL_FONT_SIZE), ch).ok())
            .map(|size| f32::from(size.width))
            .sum();
        width / 2.0 + LABEL_PADDING + VERTEX_RADIUS
    }

    fn to_pixels(point: Point<f32>, pan: Point<f32>, zoom: f32) -> Point<Pixels> {
        Point {
            x: px(point.x * zoom + pan.x),
            y: px(point.y * zoom + pan.y),
        }
    }

    fn node_scale(zoom: f32) -> f32 {
        if zoom < 1.0 { zoom.sqrt() } else { zoom }
    }

    fn labels_wanted(&self) -> bool {
        let camera_is_settling =
            self.auto_fit && (!self.simulation.should_stop || self.camera_ease.is_some());
        match self.options.labels {
            LabelVisibility::Always => true,
            LabelVisibility::Never => false,
            LabelVisibility::AboveZoom(zoom) => !camera_is_settling && self.zoom >= zoom,
        }
    }

    fn advance_label_fade(&mut self, window: &mut Window) -> f32 {
        let target = if self.labels_wanted() { 1.0 } else { 0.0 };
        if self.label_visibility == target {
            self.label_fade_frame = None;
        } else {
            let now = Instant::now();
            let elapsed = self
                .label_fade_frame
                .map_or(Duration::ZERO, |last_frame| now - last_frame);
            let step = elapsed.as_secs_f32() / self.options.label_fade_duration.as_secs_f32();
            self.label_visibility = if target > self.label_visibility {
                (self.label_visibility + step).min(target)
            } else {
                (self.label_visibility - step).max(target)
            };
            self.label_fade_frame = Some(now);
            window.request_animation_frame();
        }
        let progress = self.label_visibility;
        progress * progress * (3.0 - 2.0 * progress)
    }

    fn fit_transform(graph_bounds: Bounds<f32>, viewport: Bounds<Pixels>) -> (Point<f32>, f32) {
        let available_width = f32::from(viewport.size.width) * (1.0 - 2.0 * FIT_MARGIN);
        let available_height = f32::from(viewport.size.height) * (1.0 - 2.0 * FIT_MARGIN);
        let zoom = (available_width / graph_bounds.size.width.max(1.0))
            .min(available_height / graph_bounds.size.height.max(1.0))
            .clamp(MIN_ZOOM, MAX_FIT_ZOOM);
        (
            Self::pan_centering(graph_bounds.center(), zoom, viewport),
            zoom,
        )
    }

    fn fit_to_view(&mut self, window: &mut Window) {
        let Some(graph_bounds) = self.simulation.bounds() else {
            return;
        };
        let viewport = self
            .canvas_bounds
            .get()
            .unwrap_or_else(|| Bounds::new(Point::default(), window.viewport_size()));
        let (target_pan, target_zoom) = Self::fit_transform(graph_bounds, viewport);
        if !self.simulation.should_stop {
            self.camera_ease = None;
            self.zoom = target_zoom.min(self.zoom);
            self.pan = Self::pan_centering(graph_bounds.center(), self.zoom, viewport);
            return;
        }
        let target_center = graph_bounds.center();
        let current_center = Self::viewport_center_in_graph(self.pan, self.zoom, viewport);
        let ease = match self.camera_ease.take() {
            Some(ease) => ease,
            None => {
                let center_offset = (current_center - target_center) * self.zoom;
                let is_fitted = (self.zoom / target_zoom).ln().abs() < 1e-3
                    && center_offset.x.abs() < 0.5
                    && center_offset.y.abs() < 0.5;
                if is_fitted {
                    (self.pan, self.zoom) = (target_pan, target_zoom);
                    return;
                }
                CameraEase {
                    start_time: Instant::now(),
                    start_center: current_center,
                    start_zoom: self.zoom,
                }
            }
        };
        let progress = (ease.start_time.elapsed().as_secs_f32()
            / self.options.camera_ease_duration.as_secs_f32())
        .min(1.0);
        if progress >= 1.0 {
            (self.pan, self.zoom) = (target_pan, target_zoom);
            return;
        }
        let eased = 1.0 - (1.0 - progress).powi(3);
        self.zoom =
            (ease.start_zoom.ln() + (target_zoom.ln() - ease.start_zoom.ln()) * eased).exp();
        let center = ease.start_center + (target_center - ease.start_center) * eased;
        self.pan = Self::pan_centering(center, self.zoom, viewport);
        self.camera_ease = Some(ease);
        window.request_animation_frame();
    }

    fn pan_centering(center: Point<f32>, zoom: f32, viewport: Bounds<Pixels>) -> Point<f32> {
        let viewport_center = viewport.center();
        Point {
            x: f32::from(viewport_center.x) - center.x * zoom,
            y: f32::from(viewport_center.y) - center.y * zoom,
        }
    }

    fn viewport_center_in_graph(
        pan: Point<f32>,
        zoom: f32,
        viewport: Bounds<Pixels>,
    ) -> Point<f32> {
        let viewport_center = viewport.center();
        Point {
            x: (f32::from(viewport_center.x) - pan.x) / zoom,
            y: (f32::from(viewport_center.y) - pan.y) / zoom,
        }
    }

    fn edges_path(
        edges: &[(usize, usize)],
        positions: &[Point<f32>],
        width: f32,
        pan: Point<f32>,
        zoom: f32,
        visible: Bounds<Pixels>,
    ) -> Option<Path<Pixels>> {
        let visible = visible.dilate(px(width));
        let mut builder = PathBuilder::stroke(px(width));
        let mut is_empty = true;
        for (source, target) in edges {
            let (Some(source), Some(target)) = (positions.get(*source), positions.get(*target))
            else {
                continue;
            };
            let source = Self::to_pixels(*source, pan, zoom);
            let target = Self::to_pixels(*target, pan, zoom);
            let segment_bounds = Bounds::from_corners(
                Point {
                    x: source.x.min(target.x),
                    y: source.y.min(target.y),
                },
                Point {
                    x: source.x.max(target.x),
                    y: source.y.max(target.y),
                },
            );
            if !segment_bounds.intersects(&visible) {
                continue;
            }
            builder.move_to(source);
            builder.line_to(target);
            is_empty = false;
        }
        if is_empty {
            return None;
        }
        match builder.build() {
            Ok(path) => Some(path),
            Err(error) => {
                eprintln!("failed to build graph edges: {error}");
                None
            }
        }
    }

    fn zoom_at(&mut self, screen_pos: Point<Pixels>, factor: f32) {
        let new_zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if new_zoom == self.zoom {
            return;
        }
        let ratio = new_zoom / self.zoom;
        let screen_pos = Point {
            x: f32::from(screen_pos.x),
            y: f32::from(screen_pos.y),
        };

        self.pan.x = screen_pos.x + (self.pan.x - screen_pos.x) * ratio;
        self.pan.y = screen_pos.y + (self.pan.y - screen_pos.y) * ratio;
        self.zoom = new_zoom;
        self.auto_fit = false;
    }
}

fn label_font(family: &SharedString) -> Font {
    Font {
        family: family.clone(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::default(),
        style: FontStyle::default(),
    }
}

fn default_forces(mean_radius: f32) -> Vec<Box<dyn Force>> {
    let mut repulsion = ManyBodyForce::default();
    repulsion.strength = -REPULSION_PER_SQUARED_RADIUS * mean_radius * mean_radius;
    vec![
        Box::new(LinkForce::default()),
        Box::new(repulsion),
        Box::new(CenterForce {
            strength: CENTER_STRENGTH,
        }),
        Box::new(CollideForce::default()),
    ]
}

const LABEL_PADDING: f32 = 4.;
const LABEL_FONT_SIZE: f32 = 11.;
const LABEL_LINE_HEIGHT: f32 = 16.;
const VERTEX_RADIUS: f32 = 5.;
const LABEL_FONT_SIZE_STEP: f32 = 1.06;
const MIN_EDGE_WIDTH: f32 = 0.75;
const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 4.0;
const MAX_FIT_ZOOM: f32 = 1.5;
const FIT_MARGIN: f32 = 0.05;
const REPULSION_PER_SQUARED_RADIUS: f32 = 0.0425;
const CENTER_STRENGTH: f32 = 0.02;
const ZOOM_WHEEL_SENSITIVITY: f32 = 0.004;

impl Render for ForceGraph {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.advance(window);
        if self.auto_fit {
            self.fit_to_view(window);
        }
        let pan = self.pan;
        let zoom = self.zoom;
        let node_scale = Self::node_scale(zoom);
        let label_opacity = self.advance_label_fade(window);
        let edge_width =
            (self.options.edge_width * node_scale).max(MIN_EDGE_WIDTH.min(self.options.edge_width));
        let vertices_color = self.style.vertex_color;
        let edges_color = self.style.edge_color;
        let label_color = self.style.label_color;
        let label_font_family = self.style.font_family.clone();
        let canvas_bounds = self.canvas_bounds.clone();
        let positions = self.scene.positions.clone();
        let vertex_positions = positions.clone();
        let edges = self.scene.edges.clone();
        let label_layer = (label_opacity > 0.0 || self.labels_wanted()).then(|| {
            let font_size = Self::label_font_size(node_scale);
            self.prepare_label_cache(font_size, label_color, &label_font_family);
            let label_cache = self.label_cache.clone();
            let label_half_widths = self.scene.label_half_widths.clone();
            let label_scale = f32::from(font_size) / LABEL_FONT_SIZE;
            let positions = positions.clone();
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .opacity(label_opacity)
                .child(
                    canvas(
                        |_bounds, _window, _cx| {},
                        move |bounds, _state, window, cx| {
                            let Ok(mut label_cache) = label_cache.try_borrow_mut() else {
                                return;
                            };
                            let Some(label_cache) = label_cache.as_mut() else {
                                return;
                            };
                            let line_height = px(LABEL_LINE_HEIGHT * node_scale);
                            for (index, position) in positions.iter().enumerate() {
                                let screen_position = Self::to_pixels(*position, pan, zoom);
                                let half_width =
                                    px(label_half_widths.get(index).copied().unwrap_or_default()
                                        * label_scale);
                                let label_top = screen_position.y + px(LABEL_PADDING * node_scale);
                                let estimated_bounds = Bounds::new(
                                    Point {
                                        x: screen_position.x - half_width,
                                        y: label_top,
                                    },
                                    Size {
                                        width: half_width * 2.0,
                                        height: line_height,
                                    },
                                );
                                if !estimated_bounds.intersects(&bounds) {
                                    continue;
                                }
                                let Some(shaped_line) = label_cache.line(index, window) else {
                                    continue;
                                };
                                let label_position = Point {
                                    x: screen_position.x - shaped_line.width() / 2.0,
                                    y: label_top,
                                };
                                if let Err(error) = shaped_line.paint(
                                    label_position,
                                    line_height,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                ) {
                                    eprintln!("failed to paint graph label: {error}");
                                }
                            }
                        },
                    )
                    .size_full(),
                )
        });
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                let pixel_delta = event.delta.pixel_delta(window.line_height());
                let factor = (1.0 - f32::from(pixel_delta.y) * ZOOM_WHEEL_SENSITIVITY).max(0.01);
                this.zoom_at(event.position, factor);
                cx.notify();
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _window, cx| {
                this.zoom_at(event.position, 1.0 + event.delta);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                    this.is_panning = true;
                    this.last_mouse_pos = event.position;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                if this.is_panning && event.dragging() {
                    let delta = event.position - this.last_mouse_pos;
                    this.auto_fit = false;
                    this.pan.x += f32::from(delta.x);
                    this.pan.y += f32::from(delta.y);
                    this.last_mouse_pos = event.position;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _window, _cx| {
                    this.is_panning = false;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _window, _cx| {
                    this.is_panning = false;
                }),
            )
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        canvas_bounds.set(Some(bounds));
                        Self::edges_path(&edges, &positions, edge_width, pan, zoom, bounds)
                    },
                    move |bounds, edges_path, window, _cx| {
                        if let Some(edges_path) = edges_path {
                            window.paint_path(edges_path, edges_color);
                        }
                        let radius = px(VERTEX_RADIUS * node_scale);
                        let visible = bounds.dilate(radius);
                        for position in vertex_positions.iter() {
                            let center = Self::to_pixels(*position, pan, zoom);
                            if !visible.contains(&center) {
                                continue;
                            }
                            let vertex_bounds = Bounds::centered_at(
                                center,
                                Size {
                                    width: radius * 2.0,
                                    height: radius * 2.0,
                                },
                            );
                            window.paint_quad(
                                fill(vertex_bounds, vertices_color).corner_radii(radius),
                            );
                        }
                    },
                )
                .size_full(),
            )
            .children(label_layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{construct_graph, ring, star};
    use gpui::{AppContext, Entity, TestAppContext, WindowHandle, hsla};

    struct Name(usize);

    impl Labeled for Name {
        fn label(&self) -> SharedString {
            format!("node {}", self.0).into()
        }
    }

    #[test]
    fn fitting_a_settled_layout_shows_every_node() {
        let viewport = Bounds::new(
            Point {
                x: px(80.),
                y: px(40.),
            },
            Size {
                width: px(600.),
                height: px(400.),
            },
        );
        for shape in [ring, star] {
            let mut simulation = Simulation::new(construct_graph(120, shape))
                .with_force(Box::new(LinkForce::default()))
                .with_force(Box::new(ManyBodyForce::default()))
                .with_force(Box::new(CenterForce::default()))
                .with_force(Box::new(CollideForce::default()));
            while !simulation.should_stop {
                simulation.tick();
            }
            let Some(graph_bounds) = simulation.bounds() else {
                panic!("graph should not be empty");
            };
            let (pan, zoom) = ForceGraph::fit_transform(graph_bounds, viewport);
            let margin_x = f32::from(viewport.size.width) * FIT_MARGIN - 0.5;
            let margin_y = f32::from(viewport.size.height) * FIT_MARGIN - 0.5;
            let inner = Bounds::new(
                Point {
                    x: viewport.origin.x + px(margin_x),
                    y: viewport.origin.y + px(margin_y),
                },
                Size {
                    width: viewport.size.width - px(2.0 * margin_x),
                    height: viewport.size.height - px(2.0 * margin_y),
                },
            );
            for node in simulation.graph.nodes.values() {
                let screen_position = ForceGraph::to_pixels(node.position, pan, zoom);
                assert!(
                    inner.contains(&screen_position),
                    "{screen_position:?} outside {inner:?}"
                );
            }
        }
    }

    fn setup(cx: &mut TestAppContext) -> (WindowHandle<ForceGraph>, Entity<ForceGraph>) {
        let window = cx.add_window(|_window, cx| {
            let color = hsla(0.0, 0.0, 0.5, 1.0);
            let mut graph = ForceGraph::new(GraphStyle {
                vertex_color: color,
                edge_color: color,
                label_color: color,
                font_family: "Helvetica".into(),
            });
            let ids: Vec<Uuid> = (0..12).map(|_| Uuid::new_v4()).collect();
            graph.set_data(
                ids.iter().enumerate().map(|(index, id)| (*id, Name(index))),
                ring(&ids),
                cx,
            );
            graph
        });
        let graph_view = window.root(cx).expect("window should have a root");
        (window, graph_view)
    }

    fn draw(cx: &mut TestAppContext, window: &WindowHandle<ForceGraph>) {
        let drawn = cx.update_window((*window).into(), |_root, window, cx| {
            window.draw(cx).clear(cx);
        });
        assert!(drawn.is_ok(), "window should be drawable");
    }

    fn label_lines(cx: &mut TestAppContext, graph_view: &Entity<ForceGraph>) -> usize {
        cx.read_entity(graph_view, |graph_view, _cx| {
            let label_cache = graph_view.label_cache.borrow();
            label_cache
                .as_ref()
                .and_then(|cache| cache.lines.iter().flatten().next())
                .map(|line| &**line as *const _ as usize)
                .unwrap_or_default()
        })
    }

    #[gpui::test]
    fn camera_only_zooms_out_while_settling_then_eases_to_the_fit(cx: &mut TestAppContext) {
        let (window, graph_view) = setup(cx);
        draw(cx, &window);
        let fitted_zoom = cx.read_entity(&graph_view, |graph_view, _cx| graph_view.zoom);
        let zoomed_out = fitted_zoom / 2.0;
        cx.update_entity(&graph_view, |graph_view, _cx| graph_view.zoom = zoomed_out);
        draw(cx, &window);
        let settling_zoom = cx.read_entity(&graph_view, |graph_view, _cx| graph_view.zoom);
        assert_eq!(
            settling_zoom, zoomed_out,
            "the camera zoomed in while settling"
        );

        cx.update_entity(&graph_view, |graph_view, _cx| graph_view.simulation.stop());
        draw(cx, &window);
        let easing_zoom = cx.read_entity(&graph_view, |graph_view, _cx| graph_view.zoom);
        assert!(
            easing_zoom < fitted_zoom,
            "the camera should ease, not jump"
        );
        std::thread::sleep(ForceGraphOptions::default().camera_ease_duration);
        draw(cx, &window);
        cx.read_entity(&graph_view, |graph_view, _cx| {
            let target_zoom = graph_view
                .simulation
                .bounds()
                .zip(graph_view.canvas_bounds.get())
                .map(|(graph_bounds, viewport)| {
                    ForceGraph::fit_transform(graph_bounds, viewport).1
                });
            assert_eq!(Some(graph_view.zoom), target_zoom);
            assert!(graph_view.camera_ease.is_none());
        });
    }

    #[gpui::test]
    fn labels_settle_fully_shown_or_hidden(cx: &mut TestAppContext) {
        let (window, graph_view) = setup(cx);
        let show_zoom = 0.55;
        let settled_visibility = |cx: &mut TestAppContext, zoom: f32| {
            cx.update_entity(&graph_view, |graph_view, _cx| {
                graph_view.auto_fit = false;
                graph_view.zoom = zoom;
            });
            draw(cx, &window);
            std::thread::sleep(ForceGraphOptions::default().label_fade_duration);
            draw(cx, &window);
            cx.read_entity(&graph_view, |graph_view, _cx| graph_view.label_visibility)
        };
        assert_eq!(settled_visibility(cx, show_zoom - 0.05), 0.0);
        assert_eq!(settled_visibility(cx, show_zoom + 0.05), 1.0);
    }

    #[gpui::test]
    fn idle_frames_reuse_cached_positions_and_labels(cx: &mut TestAppContext) {
        let (window, graph_view) = setup(cx);
        draw(cx, &window);
        assert_eq!(
            label_lines(cx, &graph_view),
            0,
            "labels should stay hidden while the layout settles"
        );
        cx.update_entity(&graph_view, |graph_view, _cx| graph_view.simulation.stop());
        draw(cx, &window);
        let labels_before = label_lines(cx, &graph_view);
        assert_ne!(labels_before, 0, "labels should be shaped once visible");
        let center_label_is_shaped = cx.read_entity(&graph_view, |graph_view, _cx| {
            let Some(canvas_bounds) = graph_view.canvas_bounds.get() else {
                return false;
            };
            let center = canvas_bounds.center();
            let distance_to_center = |position: &Point<f32>| {
                let screen = ForceGraph::to_pixels(*position, graph_view.pan, graph_view.zoom);
                let delta = screen - center;
                f32::from(delta.x).powi(2) + f32::from(delta.y).powi(2)
            };
            let closest = graph_view
                .scene
                .positions
                .iter()
                .enumerate()
                .min_by(|(_, first), (_, second)| {
                    distance_to_center(first).total_cmp(&distance_to_center(second))
                })
                .map(|(index, _)| index);
            let label_cache = graph_view.label_cache.borrow();
            closest
                .zip(label_cache.as_ref())
                .is_some_and(|(index, cache)| cache.lines.get(index).is_some_and(Option::is_some))
        });
        assert!(
            center_label_is_shaped,
            "the label layer should cover the whole canvas"
        );

        let positions_before = cx.read_entity(&graph_view, |graph_view, _cx| {
            graph_view.scene.positions.as_ptr()
        });
        cx.update_entity(&graph_view, |graph_view, cx| {
            graph_view.pan.x += 25.0;
            cx.notify();
        });
        draw(cx, &window);
        let positions_after = cx.read_entity(&graph_view, |graph_view, _cx| {
            graph_view.scene.positions.as_ptr()
        });
        assert_eq!(positions_before, positions_after);
        assert_eq!(label_lines(cx, &graph_view), labels_before);

        cx.update_entity(&graph_view, |graph_view, cx| {
            graph_view.zoom_at(gpui::Point::default(), 1.5);
            cx.notify();
        });
        draw(cx, &window);
        assert_ne!(
            label_lines(cx, &graph_view),
            labels_before,
            "a visibly larger font should reshape the labels"
        );
    }
}
